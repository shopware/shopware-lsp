//! PHP diagnostic helpers shared across analyzer groups.

pub use swlsp_ide::diagnostics::{
    CodeGroup, DeclaredAnalyzer, LookupError, ProblemAnalyzer, Project, ProjectAnalysis,
    Revisioned, SharedAnalysis, SummaryHandle, error, inputs, project, shared, test_support,
};

pub mod common {
    pub use super::{
        call_target_name, local_argument_expression, local_call_argument, php_type_is_subtype,
        unwrap_php_parentheses,
    };
    pub use swlsp_ide::diagnostics::common::*;
}

use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::{
    PHP_ARGUMENT_LIST, PHP_NAME, PHP_NAMED_ARGUMENT, PHP_PARENTHESIZED,
};
use swlsp_php_semantic::Snapshot;
use swlsp_php_types::{Kind as TypeKind, Type};
use swlsp_syntax::SyntaxNode;
use swlsp_textutil::eq_ignore_case;

/// The last direct `PHP_NAME` before the argument list.
pub fn call_target_name(call: &SyntaxNode) -> Option<SyntaxNode> {
    let mut target = None;
    for child in call.children() {
        if child.kind() == PHP_ARGUMENT_LIST {
            return target;
        }
        if child.kind() == PHP_NAME {
            target = Some(child);
        }
    }
    target
}

/// Whether `value` or one of its type arguments is an object type that is a
/// subtype of `target`.
pub fn php_type_is_subtype(value: &Type, snapshot: Option<&Snapshot>, target: &str) -> bool {
    let Some(snapshot) = snapshot else {
        return false;
    };
    if value.kind() == TypeKind::Object && !value.name().is_empty() {
        return snapshot.is_subtype_of(value.name(), target);
    }
    value
        .arguments()
        .iter()
        .any(|argument| php_type_is_subtype(argument, Some(snapshot), target))
}

/// The expression passed for `parameter_name` (named) or at `position`
/// (positional).
pub fn local_call_argument(
    call: &SyntaxNode,
    parameter_name: &str,
    position: usize,
) -> Option<SyntaxNode> {
    let mut positional = 0;
    for argument in phpquery::arguments(call) {
        let name = phpquery::argument_name(&argument);
        if !name.is_empty() {
            if eq_ignore_case(&name, parameter_name) {
                return local_argument_expression(&argument);
            }
            continue;
        }
        if positional == position {
            return local_argument_expression(&argument);
        }
        positional += 1;
    }
    None
}

/// The first child node of an argument, skipping the parameter name of a named
/// argument.
pub fn local_argument_expression(argument: &SyntaxNode) -> Option<SyntaxNode> {
    let mut skip_named_parameter = argument.kind() == PHP_NAMED_ARGUMENT;
    for child in argument.children() {
        if skip_named_parameter && child.kind() == PHP_NAME {
            skip_named_parameter = false;
            continue;
        }
        return Some(child);
    }
    None
}

pub fn unwrap_php_parentheses(node: &SyntaxNode) -> SyntaxNode {
    let mut node = node.clone();
    while node.kind() == PHP_PARENTHESIZED {
        let Some(child) = node.children().next() else {
            break;
        };
        node = child;
    }
    node
}
