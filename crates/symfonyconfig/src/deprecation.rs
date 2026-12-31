//! Options a bundle marks with `->setDeprecated()` in its configuration tree.
//!
//! The tree is built by one fluent chain per section. Each call moves a
//! cursor: `arrayNode('cache')` enters a node, `end()` leaves it. Replaying
//! the calls before `setDeprecated()` gives the path of the option. Sections
//! built by another method are followed through `append($this->section())` or
//! through the parameter that receives the root node.

use serde::{Deserialize, Serialize};
use swlsp_parser_php::query as php;
use swlsp_parser_php::syntax::{
    PHP_ASSIGNMENT_EXPRESSION, PHP_MEMBER_CALL, PHP_OBJECT_CREATION, PHP_PARENTHESIZED,
    PHP_VARIABLE,
};
use swlsp_syntax::SyntaxNode;
use swlsp_textutil::lowercase;

use crate::parser::static_config_string;

/// Any key of a map, or any item of a list.
pub const ANY_KEY: &str = "*";

/// How many variables, parameters and sections are followed for one option.
const MAX_DEPTH: usize = 8;
const DEFAULT_MESSAGE: &str = "The child node \"%node%\" at path \"%path%\" is deprecated.";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeprecatedOption {
    /// The keys from the root to the option, with [`ANY_KEY`] for the
    /// entries of a map or list.
    pub path: Vec<String>,
    /// The Composer package and version the deprecation names.
    pub package: String,
    pub version: String,
    /// The message with its placeholders filled in.
    pub message: String,
    /// The option of the same type beside it that the message says to use.
    pub replacement: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Frame {
    /// A node, `None` when its name is not a literal.
    Node(Option<String>),
    /// What `children()`, `validate()` and `beforeNormalization()` return:
    /// `end()` goes back to the node.
    Builder,
}

type Cursor = Vec<Frame>;

pub(crate) fn deprecated_options(class: &SyntaxNode) -> Vec<DeprecatedOption> {
    let mut result: Vec<DeprecatedOption> = Vec::new();
    for call in php::calls(class, &[]) {
        if call.kind() != PHP_MEMBER_CALL
            || !php::call_method_name(&call).eq_ignore_ascii_case("setDeprecated")
        {
            continue;
        }
        let Some(receiver) = php::call_receiver(&call) else {
            continue;
        };
        let argument = |index| {
            php::argument_expression(&call, index).map(|value| static_config_string(&value))
        };
        let (package, version, message) = match (argument(0), argument(1), argument(2)) {
            // Before Symfony 5.1 the message was the only argument.
            (Some(message), None, None) => (String::new(), String::new(), message),
            (package, version, message) => (
                package.flatten().unwrap_or_default(),
                version.flatten().unwrap_or_default(),
                message.unwrap_or_else(|| Some(DEFAULT_MESSAGE.to_owned())),
            ),
        };
        let Some(message) = message else { continue };
        for path in cursors(class, &receiver, 0).iter().filter_map(path) {
            let Some((name, parent)) = path.split_last() else {
                continue;
            };
            if result.iter().any(|known| known.path == path) {
                continue;
            }
            result.push(DeprecatedOption {
                message: message
                    .replace("%node%", name)
                    .replace("%path%", &parent.join(".")),
                replacement: replacement(class, &receiver, &message, &path),
                package: package.clone(),
                version: version.clone(),
                path,
            });
        }
    }
    result.sort_by(|left, right| left.path.cmp(&right.path));
    result
}

/// The keys of the node at `cursor`, `None` when one is not known.
fn path(cursor: &Cursor) -> Option<Vec<String>> {
    if !matches!(cursor.last(), Some(Frame::Node(_))) {
        return None;
    }
    cursor
        .iter()
        .filter_map(|frame| match frame {
            Frame::Node(name) => Some(name.clone()),
            Frame::Builder => None,
        })
        .collect()
}

/// Where `expression` stands in the tree; several places when a section is
/// used more than once.
fn cursors(class: &SyntaxNode, expression: &SyntaxNode, depth: usize) -> Vec<Cursor> {
    if depth > MAX_DEPTH {
        return Vec::new();
    }
    let mut calls = Vec::new();
    let mut base = expression.clone();
    loop {
        let next = match base.kind() {
            PHP_PARENTHESIZED => base.children().next(),
            PHP_MEMBER_CALL => {
                calls.push(base.clone());
                php::call_receiver(&base)
            }
            _ => break,
        };
        let Some(next) = next else {
            return Vec::new();
        };
        base = next;
    }
    let mut result = match base.kind() {
        PHP_VARIABLE => variable_cursors(class, &base, depth),
        PHP_OBJECT_CREATION => section_cursors(class, &base, depth),
        _ => return Vec::new(),
    };
    for call in calls.iter().rev() {
        let method = lowercase(&php::call_method_name(call));
        result.retain_mut(|cursor| advance(cursor, &method, call));
    }
    result
}

/// Moves `cursor` as the call does, `false` when it leaves the known tree.
fn advance(cursor: &mut Cursor, method: &str, call: &SyntaxNode) -> bool {
    match method {
        "children" | "validate" | "beforenormalization" => cursor.push(Frame::Builder),
        "end" => return cursor.pop().is_some() && !cursor.is_empty(),
        "getrootnode" | "getnode" => {}
        "root" => cursor.push(Frame::Node(literal_argument(call))),
        "find" => return false,
        _ if method.ends_with("prototype") => {
            cursor.push(Frame::Node(Some(ANY_KEY.to_owned())));
        }
        _ if method.ends_with("node") => cursor.push(Frame::Node(literal_argument(call))),
        _ => {}
    }
    true
}

fn literal_argument(call: &SyntaxNode) -> Option<String> {
    php::argument_expression(call, 0)
        .and_then(|value| static_config_string(&value))
        .filter(|name| !name.is_empty())
}

/// The value last assigned to a variable, or the arguments of the calls when
/// it is a parameter.
fn variable_cursors(class: &SyntaxNode, variable: &SyntaxNode, depth: usize) -> Vec<Cursor> {
    let name = php::variable_name(variable);
    let Some(function) = php::function_like_at(variable) else {
        return Vec::new();
    };
    let value = php::nodes(&function, &[PHP_ASSIGNMENT_EXPRESSION])
        .into_iter()
        .rfind(|assignment| {
            assignment.text_range().end() <= variable.text_range().start()
                && php::function_like_at(assignment).as_ref() == Some(&function)
                && assignment.children().next().is_some_and(|target| {
                    target.kind() == PHP_VARIABLE && php::variable_name(&target) == name
                })
        })
        .and_then(|assignment| php::assignment_value(&assignment));
    if let Some(value) = value {
        return cursors(class, &value, depth + 1);
    }
    let Some(position) = php::parameters(&function)
        .position(|parameter| php::parameter_name(&parameter).strip_prefix('$') == Some(&name))
    else {
        return Vec::new();
    };
    own_calls(class, &php::method_name(&function))
        .filter_map(|call| php::argument_expression(&call, position))
        .flat_map(|argument| cursors(class, &argument, depth + 1))
        .collect()
}

/// The root node of `new TreeBuilder('name')`: the root of the bundle, or a
/// section below the places it is appended to.
fn section_cursors(class: &SyntaxNode, creation: &SyntaxNode, depth: usize) -> Vec<Cursor> {
    if !php::object_class_name(creation).ends_with("TreeBuilder") {
        return Vec::new();
    }
    let node = literal_argument(creation).map(|name| Frame::Node(Some(name)));
    let Some(function) = php::function_like_at(creation) else {
        return Vec::new();
    };
    let method = php::method_name(&function);
    if method.eq_ignore_ascii_case("getConfigTreeBuilder") {
        // Without a name, the legacy `root('name')` follows.
        return vec![node.into_iter().collect()];
    }
    let Some(node) = node else {
        return Vec::new();
    };
    own_calls(class, &method)
        .filter_map(|section| {
            let append = section.parent().and_then(|parent| php::call_at(&parent))?;
            let appended = php::argument_expression(&append, 0)?;
            (php::call_method_name(&append).eq_ignore_ascii_case("append")
                && appended.text_range() == section.text_range())
            .then(|| php::call_receiver(&append))
            .flatten()
        })
        .flat_map(|parent| cursors(class, &parent, depth + 1))
        .map(|mut cursor| {
            cursor.push(node.clone());
            cursor
        })
        .collect()
}

/// The `$this->method()` calls in `class`.
fn own_calls(class: &SyntaxNode, method: &str) -> impl Iterator<Item = SyntaxNode> + use<> {
    let method = method.to_owned();
    php::calls(class, &[]).into_iter().filter(move |call| {
        call.kind() == PHP_MEMBER_CALL
            && !method.is_empty()
            && php::call_method_name(call).eq_ignore_ascii_case(&method)
            && php::call_receiver(call).is_some_and(|receiver| {
                receiver.kind() == PHP_VARIABLE && php::variable_name(&receiver) == "this"
            })
    })
}

/// The option `message` says to use, when the tree declares it beside the
/// deprecated one with the same type.
fn replacement(
    class: &SyntaxNode,
    node: &SyntaxNode,
    message: &str,
    path: &[String],
) -> Option<String> {
    let (own, parent) = path.split_last()?;
    // `use the "x" option`, but not `use per-metric "x"`: that is another one.
    let advice = message
        .get(message.to_ascii_lowercase().rfind("use ")? + 4..)?
        .trim_start_matches("the ");
    let quote = advice
        .chars()
        .next()
        .filter(|quote| matches!(quote, '"' | '`' | '\''))?;
    let name = advice[1..]
        .split(quote)
        .next()
        .filter(|name| *name != own && !name.is_empty() && !name.contains(['.', '%', ' ']))?;
    let function = php::function_like_at(node)?;
    let declares = |call: &SyntaxNode, name: &str, path: &[String]| {
        literal_argument(call).as_deref() == Some(name)
            && cursors(class, call, 0)
                .iter()
                .filter_map(self::path)
                .any(|found| found == path)
    };
    let nodes: Vec<SyntaxNode> = php::calls(&function, &[])
        .into_iter()
        .filter(|call| {
            call.kind() == PHP_MEMBER_CALL
                && lowercase(&php::call_method_name(call)).ends_with("node")
        })
        .collect();
    let deprecated = nodes.iter().find(|call| declares(call, own, path))?;
    let sibling: Vec<String> = parent.iter().cloned().chain([name.to_owned()]).collect();
    nodes
        .iter()
        .any(|call| {
            php::call_method_name(call) == php::call_method_name(deprecated)
                && declares(call, name, &sibling)
        })
        .then(|| name.to_owned())
}
