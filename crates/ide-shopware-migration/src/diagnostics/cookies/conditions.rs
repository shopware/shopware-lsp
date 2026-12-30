//! Conditions on a cookie group inside a provider's loop, such as
//! `$group['snippet_name'] === 'cookie.groupRequired'`.

use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::{
    PHP_ARRAY_ACCESS, PHP_BINARY_EXPRESSION, PHP_BOOLEAN, PHP_FUNCTION_CALL, PHP_MEMBER_CALL,
    PHP_STRING, PHP_UNARY_EXPRESSION, PHP_VARIABLE,
};
use swlsp_syntax::SyntaxNode;
use swlsp_textutil::lowercase;

use super::arrays::{Locals, Members, compact, method_statements, single_return, trimmed_text};
use super::arrays::{is_member, unwrap_parentheses};

/// The keys every group of Shopware has, or that only exist to be checked
/// before reading the entries.
const GROUP_KEYS: [&str; 3] = ["snippet_name", "entries", "isRequired"];

/// What has to hold for a group: its name, and conditions that do not depend
/// on the group.
#[derive(Default)]
pub(super) struct GroupCondition {
    pub name: Option<SyntaxNode>,
    pub guards: Vec<String>,
}

/// How a loop refers to the current group: `$group`, or `$groups[$key]`.
#[derive(Clone)]
pub(super) struct GroupVariable {
    pub value: String,
    pub by_reference: bool,
    /// `$groups[$key]`, compacted.
    pub element: Option<String>,
    /// Every variable that depends on the loop.
    pub variables: Vec<String>,
}

impl GroupVariable {
    pub fn is(&self, node: &SyntaxNode) -> bool {
        let text = compact(node);
        text == format!("${}", self.value) || self.element.as_ref() == Some(&text)
    }

    /// Whether assigning below `node` changes the provider's groups.
    pub fn is_writable(&self, node: &SyntaxNode) -> bool {
        let text = compact(node);
        (self.by_reference && text == format!("${}", self.value))
            || self.element.as_ref() == Some(&text)
    }

    pub fn mentioned_in(&self, node: &SyntaxNode) -> bool {
        mentions_any(node, &self.variables)
    }

    /// The key in `$group['key']`.
    pub fn key(&self, node: &SyntaxNode) -> Option<String> {
        if node.kind() != PHP_ARRAY_ACCESS {
            return None;
        }
        let mut parts = node.children();
        let base = parts.next()?;
        let key = parts.next().filter(|key| key.kind() == PHP_STRING)?;
        self.is(&base).then(|| phpquery::string_value(&key))
    }
}

pub(super) fn mentions_any(node: &SyntaxNode, names: &[String]) -> bool {
    phpquery::nodes(node, &[PHP_VARIABLE])
        .iter()
        .any(|variable| names.contains(&phpquery::variable_name(variable)))
}

/// Reads `condition` (its opposite when `negated`) as a conjunction.
pub(super) fn read(
    members: &Members,
    locals: &Locals,
    group: &GroupVariable,
    condition: &SyntaxNode,
    negated: bool,
) -> Option<GroupCondition> {
    let mut result = GroupCondition::default();
    add(members, locals, group, condition, negated, &mut result)?;
    Some(result)
}

fn add(
    members: &Members,
    locals: &Locals,
    group: &GroupVariable,
    condition: &SyntaxNode,
    negated: bool,
    result: &mut GroupCondition,
) -> Option<()> {
    let condition = unwrap_parentheses(condition);
    let operator = match condition.kind() {
        PHP_BINARY_EXPRESSION | PHP_UNARY_EXPRESSION => phpquery::expression_operator(&condition),
        _ => String::new(),
    };
    if operator == "!" {
        let operand = condition.children().next()?;
        return add(members, locals, group, &operand, !negated, result);
    }
    if operator == if negated { "||" } else { "&&" } {
        for operand in condition.children() {
            add(members, locals, group, &operand, negated, result)?;
        }
        return Some(());
    }
    if !group.mentioned_in(&condition) {
        result.guards.push(if negated {
            negate(&condition)
        } else {
            trimmed_text(&condition)
        });
        return Some(());
    }
    if let Some(name) = compared_name(members, locals, group, &condition, &operator, negated) {
        // Two names on one group never match.
        return result.name.replace(name).is_none().then_some(());
    }
    if is_shape_check(group, &condition, &operator, negated) {
        return Some(());
    }
    if condition.kind() == PHP_MEMBER_CALL && !negated {
        return add_helper(members, group, &condition, result);
    }
    None
}

/// `$this->isRequiredGroup($group)`, a helper that only returns a condition
/// on its parameter.
fn add_helper(
    members: &Members,
    group: &GroupVariable,
    call: &SyntaxNode,
    result: &mut GroupCondition,
) -> Option<()> {
    let name = phpquery::call_method_name(call);
    let mut arguments = phpquery::arguments(call);
    let argument = arguments.next()?.children().next()?;
    if arguments.next().is_some()
        || !group.is(&argument)
        || compact(&phpquery::call_receiver(call)?) != "$this"
    {
        return None;
    }
    let method = members.method(&name)?;
    method_statements(&method)?;
    let mut parameters = phpquery::parameters(&method);
    let parameter = phpquery::parameter_name(&parameters.next()?);
    if parameters.next().is_some() {
        return None;
    }
    let parameter = parameter.trim_start_matches('$').to_owned();
    let inner = read(
        members,
        &Locals::new(),
        &GroupVariable {
            variables: vec![parameter.clone()],
            value: parameter,
            by_reference: false,
            element: None,
        },
        &single_return(&method)?,
        false,
    )?;
    result.guards.extend(inner.guards);
    match inner.name {
        Some(name) => result.name.replace(name).is_none().then_some(()),
        None => Some(()),
    }
}

/// The other side of a comparison with `$group['snippet_name']`.
fn compared_name(
    members: &Members,
    locals: &Locals,
    group: &GroupVariable,
    condition: &SyntaxNode,
    operator: &str,
    negated: bool,
) -> Option<SyntaxNode> {
    let equal = match operator {
        "===" | "==" => true,
        "!==" | "!=" => false,
        _ => return None,
    };
    if equal == negated {
        return None;
    }
    let sides: Vec<SyntaxNode> = condition.children().collect();
    let [left, right] = sides.as_slice() else {
        return None;
    };
    let name = if is_group_name(group, left) {
        right
    } else if is_group_name(group, right) {
        left
    } else {
        return None;
    };
    members
        .scalar(name, locals)
        .filter(|name| !group.mentioned_in(name))
        .filter(|name| name.kind() == PHP_STRING || is_member(name))
}

fn is_group_name(group: &GroupVariable, node: &SyntaxNode) -> bool {
    let node = unwrap_parentheses(node);
    let node =
        if node.kind() == PHP_BINARY_EXPRESSION && phpquery::expression_operator(&node) == "??" {
            node.children().next().unwrap_or(node)
        } else {
            node
        };
    group.key(&node).as_deref() == Some("snippet_name")
}

/// A check that the group has the documented array shape, which holds for
/// every group of the event.
fn is_shape_check(
    group: &GroupVariable,
    condition: &SyntaxNode,
    operator: &str,
    negated: bool,
) -> bool {
    let known = |key: Option<String>| key.is_some_and(|key| GROUP_KEYS.contains(&key.as_str()));
    if condition.kind() == PHP_FUNCTION_CALL {
        let arguments: Vec<SyntaxNode> = phpquery::arguments(condition)
            .filter_map(|argument| argument.children().next())
            .collect();
        return match (
            lowercase(phpquery::call_name(condition).trim_start_matches('\\')).as_str(),
            arguments.as_slice(),
            negated,
        ) {
            ("is_array", [value], false) => {
                group.is(value) || group.key(value).as_deref() == Some("entries")
            }
            ("isset", values, false) => values
                .iter()
                .all(|value| group.is(value) || known(group.key(value))),
            ("empty", [value], true) => group.key(value).as_deref() == Some("snippet_name"),
            ("array_key_exists", [key, value], false) => {
                group.is(value)
                    && key.kind() == PHP_STRING
                    && known(Some(phpquery::string_value(key)))
            }
            _ => false,
        };
    }
    // `$group['isRequired'] === true`, next to the name of the required group.
    let sides: Vec<SyntaxNode> = condition.children().collect();
    matches!(sides.as_slice(), [left, right]
        if operator == "===" && !negated
            && group.key(left).as_deref() == Some("isRequired")
            && right.kind() == PHP_BOOLEAN && compact(right).eq_ignore_ascii_case("true"))
}

/// The opposite of `condition` as source text.
pub(super) fn negate(condition: &SyntaxNode) -> String {
    let condition = unwrap_parentheses(condition);
    let text = trimmed_text(&condition);
    match condition.kind() {
        PHP_UNARY_EXPRESSION if phpquery::expression_operator(&condition) == "!" => condition
            .children()
            .next()
            .map_or(text, |operand| trimmed_text(&unwrap_parentheses(&operand))),
        PHP_VARIABLE | PHP_FUNCTION_CALL | PHP_MEMBER_CALL | PHP_ARRAY_ACCESS => format!("!{text}"),
        _ if is_member(&condition) => format!("!{text}"),
        _ => format!("!({text})"),
    }
}
