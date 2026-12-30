//! Reading a provider's `getCookieGroups()` into the cookies it adds.

use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::{
    PHP_ARRAY, PHP_ARRAY_ACCESS, PHP_ARROW_FUNCTION, PHP_ASSIGNMENT_EXPRESSION, PHP_BLOCK,
    PHP_BREAK_STATEMENT, PHP_CLOSURE, PHP_CONTINUE_STATEMENT, PHP_EXPRESSION_STATEMENT,
    PHP_EXTENDS_CLAUSE, PHP_FOREACH_STATEMENT, PHP_FUNCTION_CALL, PHP_IF_STATEMENT,
    PHP_MEMBER_ACCESS, PHP_MEMBER_CALL, PHP_RETURN_STATEMENT, PHP_TRAIT_USE_DECLARATION,
    PHP_VARIABLE, PHP_YIELD_EXPRESSION, TK_AMPERSAND, TK_BLOCK_COMMENT, TK_ELLIPSIS,
    TK_LINE_COMMENT, TK_STRING,
};
use swlsp_php::NameResolver;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_textutil::lowercase;

use super::arrays::{
    Entry, Group, Locals, Members, compact, is_spread, method_statements, trimmed_text,
    unwrap_parentheses,
};
use super::conditions::{self, GroupVariable, mentions_any};
use super::{AS_DECORATOR, COOKIE_PROVIDER_INTERFACE, is_class};

/// One step of the listener.
#[derive(Clone, Debug)]
pub(super) enum Op {
    /// Source text kept as it is; `defines` names the variable an array
    /// literal is assigned to, which is dropped once nothing reads it.
    Code {
        text: String,
        defines: Option<String>,
    },
    Return,
    If {
        condition: String,
        then: Vec<Op>,
        otherwise: Vec<Op>,
    },
    Loop {
        header: String,
        body: Vec<Op>,
    },
    /// Adds a group, or its cookies to the group of that name.
    AddGroup(Group),
    /// Adds cookies to the group `name`, which `fallback` describes when it
    /// does not exist.
    AddEntries {
        name: String,
        fallback: Option<Group>,
        entries: Vec<Entry>,
    },
}

/// A decorator that only adds cookies.
pub(crate) struct Provider {
    pub(super) class: SyntaxNode,
    pub(super) method: SyntaxNode,
    pub(super) constructor: SyntaxNode,
    /// The position of the decorated service in the constructor.
    pub parameter: usize,
    /// The constructor statement that stores the decorated service.
    pub(super) assignment: Option<SyntaxNode>,
    pub(super) property: String,
    /// Helper methods whose code the listener contains.
    pub(super) inlined: Vec<SyntaxNode>,
    pub(super) ops: Vec<Op>,
    decorator: Option<SyntaxNode>,
}

impl Provider {
    pub fn read(class: &SyntaxNode, resolver: &NameResolver) -> Option<Self> {
        let is_decorator = |attribute: &SyntaxNode| {
            is_class(resolver, &phpquery::attribute_name(attribute), AS_DECORATOR)
        };
        let decorators: Vec<SyntaxNode> = phpquery::attributes(class)
            .into_iter()
            .filter(is_decorator)
            .collect();
        let decorator = match decorators.as_slice() {
            [] => None,
            [one] if compact(one).contains("CookieProviderInterface") => Some(one.clone()),
            _ => return None,
        };
        let members = Members::new(class);
        let body = phpquery::class_body(class)?;
        if phpquery::is_abstract(class)
            || phpquery::direct_child(class, PHP_EXTENDS_CLAUSE).is_some()
            || phpquery::direct_child(&body, PHP_TRAIT_USE_DECLARATION).is_some()
            || members.method("__invoke").is_some()
            // Supports versions with and without the event already.
            || compact(&body).contains("CookieGroupCollectEvent")
        {
            return None;
        }
        let method = members.method("getCookieGroups")?;
        let constructor = members.method("__construct")?;
        let decorated = |parameter: &SyntaxNode| {
            let ty = phpquery::parameter_type(parameter);
            is_class(
                resolver,
                ty.trim().trim_start_matches('?').trim(),
                COOKIE_PROVIDER_INTERFACE,
            )
        };
        let parameters: Vec<SyntaxNode> = phpquery::parameters(&constructor).collect();
        let index = parameters.iter().position(decorated)?;
        if parameters.iter().filter(|it| decorated(it)).count() != 1 {
            return None;
        }
        let parameter = &parameters[index];
        let variable = phpquery::parameter_name(parameter)
            .trim_start_matches('$')
            .to_owned();
        let statements = method_statements(&constructor)?;
        let mut mentions = statements
            .iter()
            .filter(|statement| mentions_any(statement, std::slice::from_ref(&variable)));
        // A promoted parameter has a visibility or `readonly`.
        let promoted = !phpquery::declaration_visibility(parameter).is_empty()
            || compact(parameter).contains("readonly");
        let (assignment, property) = if promoted {
            (None, variable.clone())
        } else {
            let statement = mentions.next()?.clone();
            let assignment = phpquery::direct_child(&statement, PHP_ASSIGNMENT_EXPRESSION)?;
            let property = compact(&assignment)
                .strip_prefix("$this->")?
                .strip_suffix(&format!("=${variable}"))?
                .to_owned();
            (Some(statement), property)
        };
        if mentions.next().is_some() || !property.bytes().all(is_name_byte) {
            return None;
        }

        let mut reader = Reader {
            members,
            decorated: format!("$this->{property}->getCookieGroups()"),
            property: format!("$this->{property}"),
            inlined: Vec::new(),
        };
        let mut scope = Scope::default();
        let (mut ops, _) = reader.statements(&method_statements(&method)?, &mut scope)?;
        if matches!(ops.last(), Some(Op::Return)) {
            ops.pop();
        }
        drop_unused_locals(&mut ops);
        if !adds_cookies(&ops) || contains_name(&format!("{ops:?}"), &reader.property) {
            return None;
        }
        // Everything that used the decorated service has to be gone.
        let used = phpquery::nodes(class, &[PHP_MEMBER_ACCESS])
            .iter()
            .filter(|access| compact(access) == reader.property)
            .any(|access| {
                let inside =
                    |node: &SyntaxNode| node.text_range().contains_range(access.text_range());
                !inside(&method)
                    && !reader.inlined.iter().any(inside)
                    && !assignment.as_ref().is_some_and(inside)
            });
        if used {
            return None;
        }
        Some(Self {
            class: class.clone(),
            method,
            constructor,
            parameter: index,
            assignment,
            property,
            inlined: reader.inlined,
            ops,
            decorator,
        })
    }

    /// The `#[AsDecorator]` attribute that registers the class.
    pub fn decorator_attribute(&self) -> Option<&SyntaxNode> {
        self.decorator.as_ref()
    }
}

pub(super) fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Whether `text` contains `name` and not just a longer name.
pub(super) fn contains_name(text: &str, name: &str) -> bool {
    count_name(text, name) > 0
}

fn count_name(text: &str, name: &str) -> usize {
    text.match_indices(name)
        .filter(|(at, _)| {
            !text[at + name.len()..]
                .bytes()
                .next()
                .is_some_and(is_name_byte)
        })
        .count()
}

/// The variables that hold the array of cookie groups, and the array
/// literals other variables hold.
#[derive(Clone, Default)]
struct Scope {
    groups: Vec<String>,
    locals: Locals,
}

impl Scope {
    /// Forgets the literals `node` may overwrite.
    fn forget_written(&mut self, node: &SyntaxNode) {
        for variable in phpquery::nodes(node, &[PHP_VARIABLE]) {
            if phpquery::variable_is_write(&variable) {
                self.locals.remove(&phpquery::variable_name(&variable));
            }
        }
    }
}

/// The steps of a block, and whether it always returns.
type Block = (Vec<Op>, bool);

struct Reader {
    members: Members,
    /// `$this->inner->getCookieGroups()`.
    decorated: String,
    /// `$this->inner`.
    property: String,
    inlined: Vec<SyntaxNode>,
}

impl Reader {
    fn is_groups(&self, scope: &Scope, node: &SyntaxNode) -> bool {
        let node = unwrap_parentheses(node);
        (node.kind() == PHP_VARIABLE && scope.groups.contains(&phpquery::variable_name(&node)))
            || compact(&node) == self.decorated
    }

    /// Whether `node` reads or changes the groups, directly or in a helper.
    fn touches_groups(&self, scope: &Scope, node: &SyntaxNode) -> bool {
        mentions_any(node, &scope.groups)
            || contains_name(&compact(node), &self.property)
            || phpquery::nodes(node, &[PHP_MEMBER_CALL])
                .iter()
                .any(|call| self.helper(call).is_some())
    }

    /// The method of `$this->helper()` when it uses the decorated service.
    fn helper(&self, call: &SyntaxNode) -> Option<SyntaxNode> {
        if compact(&phpquery::call_receiver(call)?) != "$this" {
            return None;
        }
        let method = self.members.method(&phpquery::call_method_name(call))?;
        contains_name(&compact(&method), &self.property).then_some(method)
    }

    fn statements(&mut self, statements: &[SyntaxNode], scope: &mut Scope) -> Option<Block> {
        let mut ops = Vec::new();
        let mut loop_variables = Vec::new();
        let mut unset = false;
        for (index, statement) in statements.iter().enumerate() {
            let rest = &statements[index + 1..];
            if statement.kind() == PHP_FOREACH_STATEMENT
                && let Some(foreach) = Foreach::read(statement)
                && self.is_groups(scope, &foreach.subject)
            {
                ops.extend(leading_comments(statement));
                let (added, returns) = self.group_loop(&foreach, scope)?;
                if returns {
                    let (rest, _) = self.statements(rest, scope)?;
                    ops.extend(with_fallback(added, rest)?);
                    ops.push(Op::Return);
                    return Some((ops, true));
                }
                ops.extend(added);
                scope.forget_written(statement);
                loop_variables.push(format!("unset(${});", foreach.value));
                continue;
            }
            // Ends the reference of a loop that no longer exists.
            if loop_variables.contains(&compact(statement)) {
                unset = true;
                continue;
            }
            let after_unset = std::mem::take(&mut unset);
            let (added, returns) = self.statement(statement, scope)?;
            // A comment behind the `unset()` belongs to it.
            if !added.is_empty()
                && !matches!(added[0], Op::Code { .. })
                && !(after_unset && comments_previous(statement))
            {
                ops.extend(leading_comments(statement));
            }
            ops.extend(added);
            if returns {
                return rest.is_empty().then_some((ops, true));
            }
        }
        Some((ops, false))
    }

    fn statement(&mut self, statement: &SyntaxNode, scope: &mut Scope) -> Option<Block> {
        if let Some((name, value)) = phpquery::simple_assignment(statement) {
            let name = name.trim_start_matches('$').to_owned();
            if compact(&unwrap_parentheses(&value)) == self.decorated {
                scope.locals.remove(&name);
                scope.groups.push(name);
                return Some((Vec::new(), false));
            }
            if scope.groups.contains(&name) {
                // `$groups = array_merge($groups, [...])`.
                return Some((self.merged_groups(&value, scope)?, false));
            }
            if value.kind() == PHP_ARRAY && !self.touches_groups(scope, &value) {
                let op = Op::Code {
                    text: source_text(statement)?,
                    defines: Some(name.clone()),
                };
                scope.locals.insert(name, value);
                return Some((vec![op], false));
            }
        }
        match statement.kind() {
            PHP_RETURN_STATEMENT => {
                let value = unwrap_parentheses(&statement.children().next()?);
                let mut ops = if self.is_groups(scope, &value) {
                    Vec::new()
                } else if value.kind() == PHP_MEMBER_CALL {
                    let method = self.helper(&value)?;
                    if self.inlined.contains(&method)
                        || phpquery::parameters(&method).next().is_some()
                    {
                        return None;
                    }
                    self.inlined.push(method.clone());
                    let body = method_statements(&method)?;
                    let (ops, returns) = self.statements(&body, &mut Scope::default())?;
                    return returns.then_some((ops, true));
                } else {
                    self.merged_groups(&value, scope)?
                };
                ops.push(Op::Return);
                return Some((ops, true));
            }
            // An unrelated statement may not end the method on its own.
            _ if !self.touches_groups(scope, statement) => {
                if leaves(statement) {
                    return None;
                }
                scope.forget_written(statement);
                let op = Op::Code {
                    text: source_text(statement)?,
                    defines: None,
                };
                return Some((vec![op], false));
            }
            PHP_IF_STATEMENT => return self.conditional(statement, scope),
            PHP_FOREACH_STATEMENT => {
                let foreach = Foreach::read(statement)?;
                if self.touches_groups(scope, &foreach.subject) {
                    return None;
                }
                let mut inner = scope.clone();
                inner.forget_written(statement);
                let (body, _) = self.statements(&foreach.body, &mut inner)?;
                scope.forget_written(statement);
                return Some((
                    vec![Op::Loop {
                        header: foreach.header,
                        body,
                    }],
                    false,
                ));
            }
            PHP_EXPRESSION_STATEMENT => {}
            _ => return None,
        }
        // `$groups[] = [...]`.
        let (target, value) = assignment(statement)?;
        let mut parts = target.children();
        let base = parts.next()?;
        if target.kind() != PHP_ARRAY_ACCESS
            || parts.next().is_some()
            || base.kind() != PHP_VARIABLE
            || !self.is_groups(scope, &base)
        {
            return None;
        }
        let array = self.members.array(&value, &scope.locals)?;
        let group = self.members.group(&array, &scope.locals)?;
        Some((vec![Op::AddGroup(group)], false))
    }

    fn conditional(&mut self, statement: &SyntaxNode, scope: &mut Scope) -> Option<Block> {
        let branches = phpquery::conditional_branches(statement);
        let (first, second) = match branches.as_slice() {
            [first] => (first, None),
            [first, second] if second.condition.is_none() => (first, Some(second)),
            _ => return None,
        };
        let condition = first.condition.as_ref()?;
        if self.touches_groups(scope, condition) {
            return None;
        }
        let (then, then_returns) =
            self.statements(&block_statements(first.body.as_ref()?), &mut scope.clone())?;
        let (otherwise, otherwise_returns) = match second {
            Some(branch) => {
                self.statements(&block_statements(branch.body.as_ref()?), &mut scope.clone())?
            }
            None => (Vec::new(), false),
        };
        scope.forget_written(statement);
        Some((
            vec![Op::If {
                condition: trimmed_text(&unwrap_parentheses(condition)),
                then,
                otherwise,
            }],
            then_returns && otherwise_returns,
        ))
    }

    /// `array_merge($groups, [...])` or `[...$groups, ...]`.
    fn merged_groups(&mut self, value: &SyntaxNode, scope: &Scope) -> Option<Vec<Op>> {
        let value = unwrap_parentheses(value);
        let mut added = Vec::new();
        if value.kind() == PHP_ARRAY {
            let mut items = phpquery::array_items(&value).into_iter();
            let first = items.next()?;
            if !is_spread(&first) || !self.is_groups(scope, &phpquery::array_item_value(&first)?) {
                return None;
            }
            for item in items {
                let node = phpquery::array_item_value(&item)?;
                if phpquery::array_item_key(&item).is_some() {
                    return None;
                }
                if is_spread(&item) {
                    added.extend(self.members.list(&node, &scope.locals)?);
                } else {
                    added.push(self.members.array(&node, &scope.locals)?);
                }
            }
        } else {
            let mut arguments = array_merge_arguments(&value)?.into_iter();
            if !self.is_groups(scope, &arguments.next()?) {
                return None;
            }
            for argument in arguments {
                added.extend(self.members.list(&argument, &scope.locals)?);
            }
        }
        added
            .iter()
            .map(|array| self.members.group(array, &scope.locals).map(Op::AddGroup))
            .collect()
    }

    /// A loop over the groups. Also returns whether it ends the method once
    /// it has found its group.
    fn group_loop(&mut self, foreach: &Foreach, scope: &Scope) -> Option<Block> {
        let element = foreach.key.as_ref().and_then(|key| {
            (foreach.subject.kind() == PHP_VARIABLE)
                .then(|| format!("{}[${key}]", compact(&foreach.subject)))
        });
        let mut variables = scope.groups.clone();
        variables.push(foreach.value.clone());
        variables.extend(foreach.key.clone());
        let group = GroupVariable {
            value: foreach.value.clone(),
            by_reference: foreach.by_reference,
            element,
            variables,
        };
        self.group_statements(&foreach.body, &group, None, &mut scope.locals.clone())
    }

    /// The statements of a loop over the groups, for the group `name`.
    fn group_statements(
        &mut self,
        statements: &[SyntaxNode],
        group: &GroupVariable,
        mut name: Option<SyntaxNode>,
        locals: &mut Locals,
    ) -> Option<Block> {
        let mut ops = Vec::new();
        for (index, statement) in statements.iter().enumerate() {
            let rest = &statements[index + 1..];
            match statement.kind() {
                PHP_BREAK_STATEMENT | PHP_CONTINUE_STATEMENT
                    if name.is_some()
                        && rest.is_empty()
                        && statement.children().next().is_none() =>
                {
                    return Some((ops, false));
                }
                PHP_RETURN_STATEMENT if name.is_some() && rest.is_empty() => {
                    let value = statement.children().next()?;
                    let returns_groups = value.kind() == PHP_VARIABLE
                        && phpquery::variable_name(&value) != group.value
                        && group.variables.contains(&phpquery::variable_name(&value));
                    return returns_groups.then_some((ops, true));
                }
                PHP_IF_STATEMENT => {
                    let branches = phpquery::conditional_branches(statement);
                    let [branch] = branches.as_slice() else {
                        return None;
                    };
                    let body = block_statements(branch.body.as_ref()?);
                    let skips = matches!(body.as_slice(), [one]
                        if one.kind() == PHP_CONTINUE_STATEMENT && one.children().next().is_none());
                    let condition = branch.condition.as_ref()?;
                    let read = conditions::read(&self.members, locals, group, condition, skips)?;
                    let matched = match (&name, read.name) {
                        (Some(_), Some(_)) => return None,
                        (known, found) => known.clone().or(found),
                    };
                    let body = if skips { rest } else { body.as_slice() };
                    let (inner, returns) = if skips && read.guards.is_empty() {
                        name = matched;
                        continue;
                    } else {
                        self.group_statements(body, group, matched, &mut locals.clone())?
                    };
                    // `return` below a condition would skip what follows the
                    // loop only sometimes.
                    if returns && !read.guards.is_empty() {
                        return None;
                    }
                    if read.guards.is_empty() {
                        ops.extend(inner);
                    } else {
                        ops.push(Op::If {
                            condition: conjunction(&read.guards),
                            then: inner,
                            otherwise: Vec::new(),
                        });
                    }
                    if skips || returns {
                        // Only the matching group gets here, so the
                        // statements after a returning branch do nothing.
                        return (skips || rest.is_empty()).then_some((ops, returns));
                    }
                    continue;
                }
                PHP_FOREACH_STATEMENT if group.mentioned_in(statement) => {
                    let foreach = Foreach::read(statement)?;
                    if group.mentioned_in(&foreach.subject) {
                        return None;
                    }
                    let (body, returns) = self.group_statements(
                        &foreach.body,
                        group,
                        name.clone(),
                        &mut Locals::new(),
                    )?;
                    if returns || foreach.body.iter().any(leaves) {
                        return None;
                    }
                    ops.push(Op::Loop {
                        header: foreach.header,
                        body,
                    });
                    continue;
                }
                _ => {}
            }
            if !group.mentioned_in(statement) {
                if leaves(statement) || contains_name(&compact(statement), &self.property) {
                    return None;
                }
                let defines = phpquery::simple_assignment(statement)
                    .filter(|(_, value)| value.kind() == PHP_ARRAY)
                    .map(|(name, value)| (name.trim_start_matches('$').to_owned(), value));
                if let Some((name, value)) = &defines {
                    locals.insert(name.clone(), value.clone());
                }
                ops.push(Op::Code {
                    text: source_text(statement)?,
                    defines: defines.map(|(name, _)| name),
                });
                continue;
            }
            let entries = self.appended_entries(statement, group, locals)?;
            ops.extend(leading_comments(statement));
            ops.push(Op::AddEntries {
                name: trimmed_text(name.as_ref()?),
                fallback: None,
                entries,
            });
        }
        // Without a condition on the name, code would run once per group.
        (name.is_some() || ops.iter().all(|op| !matches!(op, Op::Code { .. })))
            .then_some((ops, false))
    }

    /// `$group['entries'][] = [...]`, or the same with `array_merge()`.
    fn appended_entries(
        &self,
        statement: &SyntaxNode,
        group: &GroupVariable,
        locals: &Locals,
    ) -> Option<Vec<Entry>> {
        let (target, value) = assignment(statement)?;
        let is_entries = |node: &SyntaxNode| group.key(node).as_deref() == Some("entries");
        if target.kind() != PHP_ARRAY_ACCESS {
            return None;
        }
        let mut parts = target.children();
        let base = parts.next()?;
        if is_entries(&target) {
            if !group.is_writable(&base) {
                return None;
            }
            let mut arguments = array_merge_arguments(&value)?.into_iter();
            let existing = unwrap_parentheses(&arguments.next()?);
            let existing = match phpquery::expression_operator(&existing).as_str() {
                "??" => existing.children().next()?,
                _ => existing,
            };
            if !is_entries(&existing) {
                return None;
            }
            let mut entries = Vec::new();
            for argument in arguments {
                for array in self.members.list(&argument, locals)? {
                    entries.push(self.members.entry(&array)?);
                }
            }
            return (!entries.is_empty()).then_some(entries);
        }
        if parts.next().is_some()
            || !is_entries(&base)
            || !group.is_writable(&base.children().next()?)
        {
            return None;
        }
        let array = self.members.array(&value, locals)?;
        Some(vec![self.members.entry(&array)?])
    }
}

/// Joins what a loop adds to an existing group with what the code after the
/// loop does when there is no such group.
fn with_fallback(mut added: Vec<Op>, rest: Vec<Op>) -> Option<Vec<Op>> {
    let mut rest: Vec<Op> = rest
        .into_iter()
        .filter(|op| !matches!(op, Op::Return))
        .collect();
    let group = match (rest.pop(), rest.is_empty()) {
        (None, _) => return Some(added),
        (Some(Op::AddGroup(group)), true) => group,
        _ => return None,
    };
    let mut additions = added.iter_mut().filter_map(|op| match op {
        Op::AddEntries {
            fallback, entries, ..
        } => Some((fallback, entries)),
        _ => None,
    });
    let (fallback, entries) = additions.next()?;
    let cookies = |entries: &[Entry]| -> Vec<String> {
        entries.iter().map(|entry| entry.cookie.clone()).collect()
    };
    if additions.next().is_some() || cookies(entries) != cookies(&group.entries) {
        return None;
    }
    *fallback = Some(group);
    Some(added)
}

fn conjunction(conditions: &[String]) -> String {
    match conditions {
        [one] => one.clone(),
        many => many
            .iter()
            .map(|condition| {
                if condition.contains(['|', '?', '=', ' ']) {
                    format!("({condition})")
                } else {
                    condition.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(" && "),
    }
}

/// The parts of `foreach (subject as $key => $value)`.
struct Foreach {
    subject: SyntaxNode,
    key: Option<String>,
    value: String,
    by_reference: bool,
    /// `foreach (...)`.
    header: String,
    body: Vec<SyntaxNode>,
}

impl Foreach {
    fn read(statement: &SyntaxNode) -> Option<Self> {
        let children: Vec<SyntaxNode> = statement.children().collect();
        let (subject, key, value, body) = match children.as_slice() {
            [subject, value, body] => (subject, None, value, body),
            [subject, key, value, body] => (subject, Some(key), value, body),
            _ => return None,
        };
        if value.kind() != PHP_VARIABLE || body.kind() != PHP_BLOCK {
            return None;
        }
        let text = statement.text().to_string();
        let offset = |position| {
            u32::from(position) as usize - u32::from(statement.text_range().start()) as usize
        };
        let header = text
            .get(
                offset(statement.range_trimmed_trivia().start())..offset(body.text_range().start()),
            )?
            .trim()
            .to_owned();
        Some(Self {
            subject: subject.clone(),
            key: key.map(phpquery::variable_name),
            value: phpquery::variable_name(value),
            by_reference: statement.child_token_of_kind(TK_AMPERSAND).is_some(),
            header,
            body: body.children().collect(),
        })
    }
}

fn block_statements(body: &SyntaxNode) -> Vec<SyntaxNode> {
    if body.kind() == PHP_BLOCK {
        body.children().collect()
    } else {
        vec![body.clone()]
    }
}

/// Target and value of a statement that is one plain assignment.
fn assignment(statement: &SyntaxNode) -> Option<(SyntaxNode, SyntaxNode)> {
    let assignment = phpquery::direct_child(statement, PHP_ASSIGNMENT_EXPRESSION)?;
    if phpquery::expression_operator(&assignment) != "=" {
        return None;
    }
    let mut operands = assignment.children();
    Some((operands.next()?, operands.next()?))
}

fn array_merge_arguments(call: &SyntaxNode) -> Option<Vec<SyntaxNode>> {
    let call = unwrap_parentheses(call);
    if call.kind() != PHP_FUNCTION_CALL
        || lowercase(phpquery::call_name(&call).trim_start_matches('\\')) != "array_merge"
    {
        return None;
    }
    phpquery::arguments(&call)
        .map(|argument| {
            if argument.child_token_of_kind(TK_ELLIPSIS).is_some() {
                return None;
            }
            argument.children().next()
        })
        .collect()
}

/// Whether `node` can leave the enclosing method or loop.
fn leaves(node: &SyntaxNode) -> bool {
    let kinds = [
        PHP_RETURN_STATEMENT,
        PHP_BREAK_STATEMENT,
        PHP_CONTINUE_STATEMENT,
        PHP_YIELD_EXPRESSION,
    ];
    phpquery::nodes(node, &kinds).iter().any(|leaving| {
        !leaving
            .ancestors()
            .take_while(|ancestor| ancestor != node)
            .any(|ancestor| match ancestor.kind() {
                PHP_CLOSURE | PHP_ARROW_FUNCTION => true,
                PHP_FOREACH_STATEMENT => leaving.kind() != PHP_RETURN_STATEMENT,
                _ => false,
            })
            && !(node.kind() == PHP_FOREACH_STATEMENT && leaving.kind() != PHP_RETURN_STATEMENT)
    })
}

/// The statement with its comments, indented like its first line. `None`
/// when a string spans lines, as indenting would change it.
fn source_text(statement: &SyntaxNode) -> Option<String> {
    let multiline_string = statement
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .any(|token| token.kind() == TK_STRING && token.text().contains('\n'));
    if multiline_string {
        return None;
    }
    let mut text = String::new();
    for comment in leading_comments(statement) {
        if let Op::Code { text: comment, .. } = comment {
            text.push_str(&comment);
            text.push('\n');
        }
    }
    text.push_str(&dedent(statement));
    Some(text)
}

/// The trimmed text of `node`, with the indentation of its first line taken
/// from the others.
fn dedent(node: &SyntaxNode) -> String {
    let text = node.text().to_string();
    let trimmed = trimmed_text(node);
    let before = &text[..text.len() - text.trim_start().len()];
    let leading = u32::from(node.range_trimmed_trivia().start() - node.text_range().start());
    let line = text[..leading as usize]
        .rsplit('\n')
        .next()
        .unwrap_or(before);
    let indent: String = line
        .chars()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .collect();
    trimmed
        .lines()
        .map(|line| {
            line.strip_prefix(indent.as_str())
                .unwrap_or(line)
                .trim_end()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The comments above a statement.
fn leading_comments(statement: &SyntaxNode) -> Vec<Op> {
    statement
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .take_while(|token| token.kind().is_trivia())
        .filter(|token| {
            token.kind() == TK_LINE_COMMENT
                || (token.kind() == TK_BLOCK_COMMENT && !token.text().contains('\n'))
        })
        .map(|token| Op::Code {
            text: token.text().trim_end().to_owned(),
            defines: None,
        })
        .collect()
}

/// Whether the first comment above `statement` stands on the line of the
/// statement before it.
fn comments_previous(statement: &SyntaxNode) -> bool {
    statement
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .take_while(|token| token.kind().is_trivia())
        .take_while(|token| !token.text().trim().is_empty() || !token.text().contains('\n'))
        .any(|token| matches!(token.kind(), TK_LINE_COMMENT | TK_BLOCK_COMMENT))
}

fn adds_cookies(ops: &[Op]) -> bool {
    ops.iter().any(|op| match op {
        Op::AddGroup(_) | Op::AddEntries { .. } => true,
        Op::If {
            then, otherwise, ..
        } => adds_cookies(then) || adds_cookies(otherwise),
        Op::Loop { body, .. } => adds_cookies(body),
        Op::Code { .. } | Op::Return => false,
    })
}

/// Drops the assignments of array literals that only described cookies.
fn drop_unused_locals(ops: &mut Vec<Op>) {
    let texts = format!("{ops:?}");
    let occurrences = |name: &str| count_name(&texts, &format!("${name}"));
    let mut unused = Vec::new();
    collect_unused(ops, &occurrences, &mut unused);
    retain_used(ops, &unused);
}

fn collect_unused(ops: &[Op], occurrences: &dyn Fn(&str) -> usize, unused: &mut Vec<String>) {
    for op in ops {
        match op {
            Op::Code {
                defines: Some(name),
                ..
            } if occurrences(name) == 1 => unused.push(name.clone()),
            Op::If {
                then, otherwise, ..
            } => {
                collect_unused(then, occurrences, unused);
                collect_unused(otherwise, occurrences, unused);
            }
            Op::Loop { body, .. } => collect_unused(body, occurrences, unused),
            _ => {}
        }
    }
}

fn retain_used(ops: &mut Vec<Op>, unused: &[String]) {
    ops.retain_mut(|op| match op {
        Op::Code {
            defines: Some(name),
            ..
        } => !unused.contains(name),
        Op::If {
            then, otherwise, ..
        } => {
            retain_used(then, unused);
            retain_used(otherwise, unused);
            true
        }
        Op::Loop { body, .. } => {
            retain_used(body, unused);
            true
        }
        _ => true,
    });
}
