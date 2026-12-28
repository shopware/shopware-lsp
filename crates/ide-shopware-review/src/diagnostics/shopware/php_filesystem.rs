//! Writes to the local disk. A Shopware installation may run on several
//! servers, so files belong in Flysystem; only the temporary directory is
//! the server's own.

use std::collections::HashSet;

use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::*;
use swlsp_syntax::rowan::NodeOrToken;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_textutil::{eq_ignore_case, lowercase};

use super::php_local::{normalized_local_function_name, php_integer_literal};
use super::php_semantic::{Run, SHOPWARE_PHP_LOCAL_WRITE_CODE};
use super::util::node_text;
use crate::diagnostics::common::{call_target_name, local_call_argument, unwrap_php_parentheses};

const ZIP_ARCHIVE_CLASS: &str = "ZipArchive";
const FILESYSTEM_CLASS: &str = "Symfony\\Component\\Filesystem\\Filesystem";

/// `ZipArchive::CREATE | ZipArchive::OVERWRITE`.
const ZIP_WRITE_FLAGS: i64 = 1 | 8;

/// The writing methods of Symfony's `Filesystem`.
const FILESYSTEM_WRITERS: [&str; 14] = [
    "dumpfile",
    "mkdir",
    "touch",
    "remove",
    "chmod",
    "chown",
    "chgrp",
    "rename",
    "symlink",
    "hardlink",
    "mirror",
    "copy",
    "tempnam",
    "appendtofile",
];

impl Run<'_> {
    pub(super) fn check_filesystem_function(&mut self, call: &SyntaxNode) {
        let name = normalized_local_function_name(call);
        let argument = |parameter: &str, position: usize| {
            local_call_argument(call, parameter, position)
                .map(|value| unwrap_php_parentheses(&value))
        };
        let local = match name.as_str() {
            "file_put_contents" | "unlink" => argument("filename", 0).map(|path| vec![path]),
            "mkdir" | "rmdir" => argument("directory", 0).map(|path| vec![path]),
            "symlink" => argument("link", 1).map(|path| vec![path]),
            "rename" => argument("from", 0)
                .zip(argument("to", 1))
                .map(|(from, to)| vec![from, to]),
            "fopen" => argument("filename", 0)
                .zip(argument("mode", 1))
                .filter(|(_, mode)| is_write_mode(mode))
                .map(|(path, _)| vec![path]),
            _ => None,
        };
        let Some(paths) = local else {
            return;
        };
        if paths.iter().all(is_temporary_path) {
            return;
        }
        self.report_local_write(call, &format!("{name}()"));
    }

    pub(super) fn check_filesystem_method(&mut self, call: &SyntaxNode) {
        let method = phpquery::call_method_name(call);
        let name = lowercase(&method);
        let zip = name == "open";
        if !zip && !FILESYSTEM_WRITERS.contains(&name.as_str()) {
            return;
        }
        let Some(first) = phpquery::argument_expression(call, 0) else {
            return;
        };
        let mut paths = vec![first];
        if zip {
            if !phpquery::argument_expression(call, 1).is_some_and(|flags| creates_archive(&flags))
            {
                return;
            }
        } else if (name == "copy" || name == "rename")
            && let Some(second) = phpquery::argument_expression(call, 1)
        {
            paths.push(second);
        }
        if paths.iter().all(is_temporary_path) {
            return;
        }
        let Some(receiver) = phpquery::call_receiver(call) else {
            return;
        };
        if zip {
            if self.is_instance(&receiver, ZIP_ARCHIVE_CLASS) {
                self.report_local_write(call, "ZipArchive::open() in create mode");
            }
        } else if self.is_instance(&receiver, FILESYSTEM_CLASS) {
            self.report_local_write(call, &format!("Filesystem::{method}()"));
        }
    }

    fn report_local_write(&mut self, call: &SyntaxNode, what: &str) {
        let range = call_target_name(call).map_or_else(
            || call.range_trimmed_trivia(),
            |name| name.range_trimmed_trivia(),
        );
        self.add(
            SHOPWARE_PHP_LOCAL_WRITE_CODE,
            range,
            format!(
                "{what} writes to the local disk; use Flysystem, or a path below \
                 sys_get_temp_dir() for temporary files"
            ),
        );
    }
}

/// A literal `fopen()` mode that creates or changes the file.
fn is_write_mode(mode: &SyntaxNode) -> bool {
    let mode = phpquery::string_value(mode);
    let mut characters = mode.chars();
    characters
        .next()
        .is_some_and(|first| matches!(first, 'w' | 'a' | 'x' | 'c'))
        && characters.all(|character| matches!(character, '+' | 'b'))
}

/// Whether `flags` contain `ZipArchive::CREATE` or `ZipArchive::OVERWRITE`.
fn creates_archive(flags: &SyntaxNode) -> bool {
    let text = node_text(flags);
    text.contains("CREATE")
        || text.contains("OVERWRITE")
        || php_integer_literal(Some(&unwrap_php_parentheses(flags)))
            .is_some_and(|flags| flags & ZIP_WRITE_FLAGS != 0)
}

/// Whether `path` is a standard stream or names the temporary directory:
/// built from `sys_get_temp_dir()` or `tempnam()`, kept in something
/// called `temp` or `tmp`, or assigned from a local temporary path / helper.
fn is_temporary_path(path: &SyntaxNode) -> bool {
    let scope = enclosing_scope(path);
    let class = enclosing_class(path);
    let mut visited = HashSet::new();
    is_temporary_expr(path, scope.as_ref(), class.as_ref(), &mut visited)
}

fn is_direct_temporary_text(path: &SyntaxNode) -> bool {
    let text = lowercase(node_text(path).trim());
    ["temp", "tmp", "php://std", "php://memory", "php://output"]
        .iter()
        .any(|marker| text.contains(marker))
        || ["stdin", "stdout", "stderr"].contains(&text.trim_start_matches('\\'))
}

fn is_temporary_expr(
    expr: &SyntaxNode,
    scope: Option<&SyntaxNode>,
    class: Option<&SyntaxNode>,
    visited: &mut HashSet<String>,
) -> bool {
    let expr = unwrap_php_parentheses(expr);
    if is_direct_temporary_text(&expr) {
        return true;
    }
    match expr.kind() {
        PHP_BINARY_EXPRESSION if direct_operator(&expr) == "." => expr
            .children()
            .next()
            .is_some_and(|lhs| is_temporary_expr(&lhs, scope, class, visited)),
        PHP_STRING => interpolated_prefix_variable_name(&expr).is_some_and(|var| {
            is_temporary_variable(&var, expr.text_range().start(), scope, class, visited)
        }),
        PHP_VARIABLE => {
            let var = phpquery::variable_key(&expr);
            is_temporary_variable(&var, expr.text_range().start(), scope, class, visited)
        }
        PHP_MEMBER_CALL | PHP_SCOPED_CALL => {
            let Some(class) = class else {
                return false;
            };
            if !calls_same_class(&expr) {
                return false;
            }
            let method_name = lowercase(&phpquery::call_method_name(&expr));
            if method_name.is_empty() {
                return false;
            }
            let key = format!("method:{method_name}");
            if !visited.insert(key) {
                return false;
            }
            let Some(method) = phpquery::methods(class)
                .into_iter()
                .find(|m| eq_ignore_case(&phpquery::method_name(m), &method_name))
            else {
                return false;
            };
            let mut has_return = false;
            for ret in phpquery::nodes(&method, &[PHP_RETURN_STATEMENT]) {
                if enclosing_scope(&ret).as_ref() != Some(&method) {
                    continue;
                }
                has_return = true;
                let Some(value) = ret.children().next() else {
                    return false;
                };
                if !is_temporary_expr(&value, Some(&method), Some(class), visited) {
                    return false;
                }
            }
            has_return
        }
        _ => false,
    }
}

fn is_temporary_variable(
    var: &str,
    target_start: swlsp_syntax::TextSize,
    scope: Option<&SyntaxNode>,
    class: Option<&SyntaxNode>,
    visited: &mut HashSet<String>,
) -> bool {
    let Some(scope) = scope else {
        return false;
    };
    if var.is_empty() {
        return false;
    }
    let key = format!("var:{}:{var}", u32::from(scope.text_range().start()));
    if !visited.insert(key) {
        return false;
    }
    let mut found = false;
    for assignment in phpquery::nodes(scope, &[PHP_ASSIGNMENT_EXPRESSION]) {
        if assignment.text_range().start() >= target_start {
            continue;
        }
        if enclosing_scope(&assignment).as_ref() != Some(scope) {
            continue;
        }
        let mut children = assignment.children();
        let (Some(lhs), Some(rhs)) = (children.next(), children.last()) else {
            continue;
        };
        if lhs.kind() != PHP_VARIABLE || phpquery::variable_key(&lhs) != var {
            continue;
        }
        if !is_plain_assignment(&assignment) {
            continue;
        }
        found = true;
        if !is_temporary_expr(&rhs, Some(scope), class, visited) {
            return false;
        }
    }
    found
}

fn enclosing_scope(node: &SyntaxNode) -> Option<SyntaxNode> {
    node.ancestors().skip(1).find(|ancestor| {
        matches!(
            ancestor.kind(),
            PHP_METHOD_DECLARATION | PHP_FUNCTION_DECLARATION | PHP_CLOSURE | PHP_ARROW_FUNCTION
        )
    })
}

fn enclosing_class(node: &SyntaxNode) -> Option<SyntaxNode> {
    node.ancestors().skip(1).find(|ancestor| {
        matches!(
            ancestor.kind(),
            PHP_CLASS_DECLARATION | PHP_TRAIT_DECLARATION
        )
    })
}

fn direct_operator(node: &SyntaxNode) -> String {
    node.children_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .find(|token| token.kind() == TK_OPERATOR)
        .map_or_else(String::new, |token| token.text().trim().to_owned())
}

fn is_plain_assignment(assignment: &SyntaxNode) -> bool {
    assignment
        .children_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .any(|token| token.kind() == TK_EQUALS && token.text().trim() == "=")
}

fn calls_same_class(call: &SyntaxNode) -> bool {
    match call.kind() {
        PHP_MEMBER_CALL => phpquery::call_receiver(call)
            .is_some_and(|receiver| node_text(&receiver).trim() == "$this"),
        PHP_SCOPED_CALL => phpquery::call_receiver(call).is_some_and(|receiver| {
            matches!(
                lowercase(node_text(&receiver).trim()).as_str(),
                "self" | "static"
            )
        }),
        _ => false,
    }
}

/// Extracts `$name` when a double-quoted PHP string begins with `$name` or `{$name}`.
fn interpolated_prefix_variable_name(string: &SyntaxNode) -> Option<String> {
    let text = node_text(string);
    let trimmed = text.trim();
    let rest = trimmed
        .strip_prefix("\"{$")
        .or_else(|| trimmed.strip_prefix("\"$"))?;
    let name_len = rest
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        .count();
    (name_len > 0).then(|| format!("${}", &rest[..name_len]))
}
