//! The entity a Criteria in Administration code is searched on.
//!
//! A Criteria object carries no entity: the entity is the one of the
//! repository it is handed to. This follows that hand-over inside one file,
//! so a field path can be resolved against the right definition.

mod chain;
mod locals;

use locals::Locals;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use swlsp_parser_js::query as jsquery;
use swlsp_parser_js::syntax::{
    JS_ARGUMENT_LIST, JS_ARROW_FUNCTION, JS_CALL_EXPRESSION, JS_EXPRESSION_STATEMENT, JS_FUNCTION,
    JS_IDENTIFIER, JS_MEMBER_EXPRESSION, JS_METHOD, JS_PARENTHESIZED, JS_PROPERTY,
    JS_RETURN_STATEMENT, JS_VARIABLE_DECLARATION, TK_OPERATOR,
};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, rowan::NodeOrToken};

use crate::context::{JsEntityReferenceKind, js_entity_reference_at};
use crate::index::Definition;
use crate::{CriteriaRoot, FieldPath};

/// How many `const inner = outer.getAssociation(...)` hops are followed.
const MAX_ALIAS_DEPTH: usize = 4;
/// Repository methods that take the Criteria.
const SEARCH_METHODS: &[&str] = &["search", "searchIds", "get", "aggregate"];

/// Answers which entity the member `member` of the component `component`
/// is searched on, from outside the file at hand.
pub type BaseCriteria<'a> = &'a dyn Fn(&str, &str) -> Option<String>;

/// The definition whose fields the path segment at `offset` names: the
/// searched entity, followed through the associations before the cursor.
/// `base` resolves a Criteria inherited from the component a file overrides
/// or extends.
pub fn js_criteria_definition<'a>(
    definitions: &'a [Definition],
    node: &SyntaxNode,
    offset: u32,
    base: BaseCriteria<'_>,
) -> Option<&'a Definition> {
    let root = js_criteria_root_with(node, base)?;
    let string = jsquery::string_at(node)?;
    let value = jsquery::string_value(&string);
    let path = FieldPath {
        value: &value,
        start: string.range_trimmed_trivia().start() + swlsp_syntax::TextSize::from(1),
    };
    Some(root.field_at(definitions, path, offset)?.definition)
}

/// What holds the Criteria a field path belongs to.
#[derive(Debug, PartialEq, Eq)]
enum Holder {
    /// A local variable (`criteria.addFilter(…)`).
    Local(String),
    /// A component member (`this.criteria.addFilter(…)`).
    Member(String),
    /// The same inline constructor, including inside a fluent call.
    Creation(TextRange),
    /// A receiver we cannot follow, such as a standalone filter.
    Unnamed,
}

/// The repositories a file creates, separating `this.<member>` properties from
/// function-scoped local variables. `None` records a dynamic `create(...)`
/// assignment so an ambiguous holder never resolves to a single static entity.
#[derive(Default)]
struct Repositories {
    members: BTreeMap<String, BTreeSet<Option<String>>>,
    locals: HashMap<(Option<TextRange>, String), BTreeSet<Option<String>>>,
}

impl Repositories {
    fn member(&self, name: &str) -> Option<String> {
        single_entity(self.members.get(name)?)
    }

    fn local(&self, site: &SyntaxNode, name: &str) -> Option<String> {
        for scope in site.ancestors().skip(1).filter(is_function_scope) {
            if let Some(entities) = self
                .locals
                .get(&(Some(scope.text_range()), name.to_owned()))
            {
                return single_entity(entities);
            }
            if scope_declares_parameter(&scope, name) {
                return None;
            }
        }
        single_entity(self.locals.get(&(None, name.to_owned()))?)
    }
}

/// The repositories a file creates and the searches it runs on them.
pub struct JsCriteriaScopes {
    repositories: Repositories,
    searches: Vec<Search>,
    locals: Locals,
    returns: Vec<SyntaxNode>,
}

impl JsCriteriaScopes {
    pub fn new(root: &SyntaxNode) -> Self {
        Self::collect(root, true)
    }

    fn for_members(root: &SyntaxNode) -> Self {
        Self::collect(root, false)
    }

    fn collect(root: &SyntaxNode, need_aliases: bool) -> Self {
        // An inspection resolves every literal in this file. Collect its
        // possible aliases and returns alongside the calls, once per tree.
        let mut calls = Vec::new();
        let mut locals = Locals::default();
        let mut returns = Vec::new();
        for node in root.descendants() {
            match node.kind() {
                JS_CALL_EXPRESSION => calls.push(node),
                JS_VARIABLE_DECLARATION | JS_EXPRESSION_STATEMENT if need_aliases => {
                    locals.collect(&node)
                }
                JS_RETURN_STATEMENT if need_aliases => returns.push(node),
                _ => {}
            }
        }
        let repositories = repositories(&calls);
        let searches = calls
            .iter()
            .filter_map(|call| search(call, &repositories))
            .collect();
        Self {
            repositories,
            searches,
            locals,
            returns,
        }
    }

    /// The entity of the searches that take the component member `name`.
    fn searched_member(&self, name: &str) -> Option<String> {
        single(
            self.searches
                .iter()
                .filter(|search| matches!(&search.holder, Holder::Member(member) if member == name))
                .map(|search| search.entity.as_str()),
        )
    }

    /// `productCriteria` beside `productRepository`: the Criteria is handed
    /// over in a template, the names pair them.
    fn paired(&self, name: &str) -> Option<String> {
        let repository = format!("{}Repository", name.strip_suffix("Criteria")?);
        self.repositories.member(&repository)
    }
}

/// The entity each named member of a file is searched on, for the members
/// that hold or return a Criteria. This is what a file that overrides the
/// component looks up.
pub fn js_criteria_members(root: &SyntaxNode) -> BTreeMap<String, String> {
    let file = JsCriteriaScopes::for_members(root);
    let mut members = BTreeMap::new();
    if file.repositories.members.is_empty() && file.repositories.locals.is_empty() {
        return members;
    }
    for member in jsquery::nodes(root, &[JS_METHOD, JS_PROPERTY]) {
        let Some(name) = jsquery::property_name(&member) else {
            continue;
        };
        if members.contains_key(&name) {
            continue;
        }
        if let Some(entity) = file.searched_member(&name).or_else(|| file.paired(&name)) {
            members.insert(name, entity);
        }
    }
    members
}

/// The entity the Criteria field path at `node` is resolved against. `None`
/// when the file does not show which repository receives the Criteria.
pub fn js_criteria_root(node: &SyntaxNode) -> Option<CriteriaRoot> {
    js_criteria_root_with(node, &|_, _| None)
}

/// [`js_criteria_root`], asking `base` when the file overrides or extends a
/// component and the Criteria is one of that component's.
pub fn js_criteria_root_with(node: &SyntaxNode, base: BaseCriteria<'_>) -> Option<CriteriaRoot> {
    let root = node.ancestors().last()?;
    JsCriteriaScopes::new(&root).resolve(node, Some(base))
}

impl JsCriteriaScopes {
    /// Diagnostics require a visible hand-off to a repository in this file.
    /// Name pairing and inherited component guesses are for interactive use.
    pub fn confirmed_root(&self, node: &SyntaxNode) -> Option<CriteriaRoot> {
        self.resolve(node, None)
    }

    fn resolve(&self, node: &SyntaxNode, base: Option<BaseCriteria<'_>>) -> Option<CriteriaRoot> {
        let string = jsquery::string_at(node)?;
        let scope = string.ancestors().find(is_function_scope);
        let scope_range = scope.as_ref().map(SyntaxNode::text_range);
        let (holder, associations) = criteria_holder(&string, scope_range, &self.locals)?;
        let method = scope.as_ref().and_then(jsquery::property_name);

        let held = || match &holder {
            Holder::Local(name) => single(
                self.searches
                    .iter()
                    .filter(|search| {
                        search.holder == holder
                            && self.locals.visible(scope_range, &search.call, name)
                    })
                    .map(|search| search.entity.as_str()),
            ),
            Holder::Creation(_) => self
                .searches
                .iter()
                .find(|search| search.holder == holder)
                .map(|search| search.entity.clone()),
            Holder::Member(name) => self.searched_member(name),
            Holder::Unnamed => None,
        };
        // The enclosing method returns the Criteria, and a search takes it.
        let returned = || {
            let entity = self.searched_member(method.as_deref()?)?;
            // A standalone filter or sort in the same method can be reused
            // on several child criteria. Only trust the returned object.
            if base.is_none() && !returns_holder(&self.returns, scope.as_ref()?, &holder) {
                return None;
            }
            Some(entity)
        };
        let paired = || match &holder {
            Holder::Member(name) => self.paired(name),
            _ => self.paired(method.as_deref()?),
        };
        // The Criteria belongs to the component this file overrides or extends.
        let inherited = || {
            let base = base?;
            let component = base_component(&string)?;
            let member = match &holder {
                Holder::Local(name) => self
                    .locals
                    .super_member(scope_range, name)
                    .or_else(|| method.clone()),
                Holder::Member(name) => Some(name.clone()),
                Holder::Unnamed | Holder::Creation(_) => method.clone(),
            }?;
            base(&component, &member)
        };
        let entity = held()
            .or_else(returned)
            .or_else(|| base.and_then(|_| paired()))
            .or_else(inherited)?;
        Some(CriteriaRoot {
            entity,
            associations,
        })
    }
}

fn returns_holder(returns: &[SyntaxNode], scope: &SyntaxNode, holder: &Holder) -> bool {
    returns
        .iter()
        .filter(|node| scope.text_range().contains_range(node.text_range()))
        .any(|statement| {
            if statement.ancestors().find(is_function_scope).as_ref() != Some(scope) {
                return false;
            }
            let Some(expression) = statement.first_child() else {
                return false;
            };
            expression.next_sibling().is_none() && chain::root(expression).as_ref() == Some(holder)
        })
}

/// The component the registration around `node` builds on: the target of
/// `Component.override('target', …)` or the parent of
/// `Component.extend('name', 'parent', …)`.
fn base_component(node: &SyntaxNode) -> Option<String> {
    node.ancestors()
        .filter(|ancestor| ancestor.kind() == JS_CALL_EXPRESSION)
        .find_map(|call| {
            let callee = call.first_child()?;
            let name = jsquery::call_name(&callee)?;
            let index = if name.ends_with("Component.override") {
                0
            } else if name.ends_with("Component.extend") {
                1
            } else {
                return None;
            };
            let target = jsquery::string_value(&jsquery::string_argument(&call, index)?);
            (!target.is_empty()).then_some(target)
        })
}

/// What holds the Criteria the string belongs to, and the associations
/// entered between that holder and the string.
fn criteria_holder(
    string: &SyntaxNode,
    scope: Option<TextRange>,
    locals: &Locals,
) -> Option<(Holder, Vec<String>)> {
    let Some((mut holder, mut associations)) = owning_call(string)
        .and_then(|call| chain::receiver(&call))
        .and_then(chain::trace)
    else {
        return Some((Holder::Unnamed, Vec::new()));
    };
    if matches!(holder, Holder::Creation(_)) {
        let target = assigned_criteria(string, &holder, scope, locals).unwrap_or(holder);
        return Some((target, associations));
    }
    for _ in 0..MAX_ALIAS_DEPTH {
        let Holder::Local(name) = &holder else {
            break;
        };
        let Some(binding) = locals.get(scope, name) else {
            break;
        };
        let Some((outer, mut hops)) = chain::trace(binding.clone()?) else {
            break;
        };
        if hops.is_empty() {
            break;
        }
        hops.append(&mut associations);
        associations = hops;
        holder = outer;
    }
    Some((holder, associations))
}

/// Bind a literal inside a fluent initializer only when the entire value
/// assigned is the very Criteria on which the call started.
fn assigned_criteria(
    string: &SyntaxNode,
    creation: &Holder,
    scope: Option<TextRange>,
    locals: &Locals,
) -> Option<Holder> {
    let mut value = string.clone();
    for parent in string.ancestors().skip(1) {
        match parent.kind() {
            JS_VARIABLE_DECLARATION | JS_EXPRESSION_STATEMENT => {
                if chain::root(value.clone()).as_ref() != Some(creation) {
                    return None;
                }
                let target = value.prev_sibling()?;
                if let Some(name) = binding_name(&target) {
                    // A preceding identifier can also be the condition of a ternary.
                    return (locals.get(scope, &name)?.as_ref()? == &value)
                        .then_some(Holder::Local(name));
                }
                if parent.kind() == JS_EXPRESSION_STATEMENT
                    && value.next_sibling().is_none()
                    && let Some(RepoHolder::Member(name)) = assigned_holder(&parent, &value, scope)
                {
                    return Some(Holder::Member(name));
                }
                return None;
            }
            JS_METHOD | JS_FUNCTION | JS_ARROW_FUNCTION | JS_RETURN_STATEMENT => return None,
            _ => value = parent,
        }
    }
    None
}

/// The Criteria method call the string is an argument of, skipping the
/// static `Criteria.equals(…)` style factories around it.
fn owning_call(string: &SyntaxNode) -> Option<SyntaxNode> {
    let mut call = jsquery::call_at(string)?;
    while jsquery::call_name(&call).is_some_and(|name| name.starts_with("Criteria.")) {
        call = jsquery::call_at(&call.parent()?)?;
    }
    Some(call)
}

/// A TypeScript annotation wraps the binding identifier in another identifier.
fn binding_name(declaration: &SyntaxNode) -> Option<String> {
    if declaration.kind() != JS_IDENTIFIER {
        return None;
    }
    let identifier = declaration
        .first_child()
        .filter(|node| node.kind() == JS_IDENTIFIER);
    local_name(identifier.as_ref().unwrap_or(declaration))
}

fn local_name(expression: &SyntaxNode) -> Option<String> {
    (expression.kind() == JS_IDENTIFIER)
        .then(|| jsquery::identifier_text(expression))
        .flatten()
        .filter(|name| name != "this")
}

/// A repository call that receives a Criteria.
struct Search {
    call: SyntaxNode,
    entity: String,
    holder: Holder,
}

fn search(call: &SyntaxNode, repositories: &Repositories) -> Option<Search> {
    let method = jsquery::call_method_name(call)?;
    if !SEARCH_METHODS.contains(&method.as_str()) {
        return None;
    }
    let object = chain::receiver(call)?;
    let entity = match object.kind() {
        JS_CALL_EXPRESSION => repository_entity(&object)?,
        JS_MEMBER_EXPRESSION => repositories.member(&jsquery::this_member(&object)?)?,
        JS_IDENTIFIER => repositories.local(call, &local_name(&object)?)?,
        _ => return None,
    };
    let criteria_index = if method == "get" { 2 } else { 0 };
    let argument = jsquery::argument(call, criteria_index)?;
    let expression = argument.first_child()?;
    if argument.range_trimmed_trivia() != expression.range_trimmed_trivia() {
        return None;
    }
    Some(Search {
        call: call.clone(),
        entity,
        holder: chain::root(expression)?,
    })
}

enum RepoHolder {
    Member(String),
    Local(Option<TextRange>, String),
}

/// The entities of the repositories a file creates, by the member or
/// function-scoped local variable they are held under.
fn repositories(calls: &[SyntaxNode]) -> Repositories {
    let mut result = Repositories::default();
    for call in calls {
        if !is_repository_factory_call(call) {
            continue;
        }
        let Some(holder) = holder_key(call) else {
            continue;
        };
        let entity = repository_entity(call);
        match holder {
            RepoHolder::Member(name) => {
                result.members.entry(name).or_default().insert(entity);
            }
            RepoHolder::Local(scope, name) => {
                result
                    .locals
                    .entry((scope, name))
                    .or_default()
                    .insert(entity);
            }
        }
    }
    result
}

fn is_repository_factory_call(call: &SyntaxNode) -> bool {
    jsquery::call_method_name(call).as_deref() == Some("create")
        && jsquery::call_name(call).is_some_and(|name| {
            name.ends_with(".create") && name.to_ascii_lowercase().contains("repositoryfactory")
        })
}

fn is_function_scope(node: &SyntaxNode) -> bool {
    matches!(node.kind(), JS_METHOD | JS_FUNCTION | JS_ARROW_FUNCTION)
}

fn scope_declares_parameter(scope: &SyntaxNode, name: &str) -> bool {
    let params = match scope.kind() {
        JS_METHOD | JS_FUNCTION => scope
            .children()
            .find(|child| child.kind() == JS_ARGUMENT_LIST),
        JS_ARROW_FUNCTION => scope.first_child().filter(|child| {
            matches!(
                child.kind(),
                JS_IDENTIFIER | JS_PARENTHESIZED | JS_ARGUMENT_LIST
            )
        }),
        _ => None,
    };
    let Some(params) = params else {
        return false;
    };
    params
        .descendants()
        .filter(|node| node.kind() == JS_IDENTIFIER)
        .any(|ident| jsquery::identifier_text(&ident).as_deref() == Some(name))
}

/// Only a complete literal identifies the repository or sub-criteria.
fn literal_argument(call: &SyntaxNode) -> Option<SyntaxNode> {
    let argument = jsquery::argument(call, 0)?;
    let string = jsquery::string_at(&argument.first_child()?)?;
    if argument.range_trimmed_trivia() != string.range_trimmed_trivia() {
        return None;
    }
    let raw = string.text_string();
    let text = raw.trim();
    let quote = text.chars().next()?;
    let value = text.strip_prefix(quote)?.strip_suffix(quote)?;
    (!value.contains(['$', '\\', quote])).then_some(string)
}

/// The entity of a repository factory call.
fn repository_entity(call: &SyntaxNode) -> Option<String> {
    let string = literal_argument(call)?;
    js_entity_reference_at(&string)
        .filter(|reference| reference.kind == JsEntityReferenceKind::Repository)
        .map(|reference| reference.name)
}

/// The member or function-scoped local variable a created repository is kept under.
fn holder_key(call: &SyntaxNode) -> Option<RepoHolder> {
    let scope = call
        .ancestors()
        .skip(1)
        .find(is_function_scope)
        .map(|node| node.text_range());
    let mut inner = call.clone();
    for ancestor in call.ancestors().skip(1) {
        match ancestor.kind() {
            JS_VARIABLE_DECLARATION => {
                let mut name = None;
                for child in ancestor.children() {
                    if child == inner {
                        return name.map(|n| RepoHolder::Local(scope, n));
                    }
                    name = binding_name(&child);
                }
                return None;
            }
            JS_EXPRESSION_STATEMENT => {
                if let Some(holder) = assigned_holder(&ancestor, &inner, scope) {
                    return Some(holder);
                }
            }
            JS_METHOD | JS_PROPERTY => {
                return jsquery::property_name(&ancestor).map(RepoHolder::Member);
            }
            JS_FUNCTION | JS_ARROW_FUNCTION => return None,
            _ => {}
        }
        inner = ancestor;
    }
    None
}

/// The target of `<target> = <value>` when `value` is the assigned side.
fn assigned_holder(
    statement: &SyntaxNode,
    value: &SyntaxNode,
    scope: Option<TextRange>,
) -> Option<RepoHolder> {
    let mut elements = statement.children_with_tokens();
    let target = elements.next()?.into_node()?;
    if target == *value {
        return None;
    }
    let assigns = elements
        .filter_map(NodeOrToken::into_token)
        .any(|token| token.kind() == TK_OPERATOR && token.text() == "=");
    if !assigns {
        return None;
    }
    match target.kind() {
        JS_IDENTIFIER => local_name(&target).map(|name| RepoHolder::Local(scope, name)),
        JS_MEMBER_EXPRESSION => jsquery::this_member(&target).map(RepoHolder::Member),
        _ => None,
    }
}

/// The one static entity of `values`, returning `None` if empty, conflicting, or dynamic.
fn single_entity(values: &BTreeSet<Option<String>>) -> Option<String> {
    if values.len() != 1 {
        return None;
    }
    values.iter().next()?.clone()
}

/// The one distinct value of `values`, if there is exactly one.
fn single<'a>(values: impl Iterator<Item = &'a str>) -> Option<String> {
    let distinct: BTreeSet<&str> = values.collect();
    (distinct.len() == 1)
        .then(|| distinct.into_iter().next().map(str::to_owned))
        .flatten()
}

#[cfg(test)]
mod tests;
