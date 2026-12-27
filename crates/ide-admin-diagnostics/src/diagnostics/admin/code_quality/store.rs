//! Store checks for JavaScript shipped in an extension's Administration.
use std::collections::HashMap;

use swlsp_lsp::{BoxError, Problem};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_parser_js::{query as js, syntax::*};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_uriutil::filepath;

use super::{literal_argument, problem, trimmed};

pub const LOCALE: &str = "admin.locale.manual-registration";
pub const LEGACY: &str = "admin.component.legacy-unmount";
pub const LOG_ONLY: &str = "admin.component.console-only-catch";
pub const HOOK: &str = "admin.component.inline-lifecycle";

/// Only module-scope imports and calls participate. A local parameter named
/// Locale or a dynamically assembled dictionary is not an autoloaded file.
#[derive(Default)]
pub(super) struct Locales {
    snippets: HashMap<String, String>,
    aliases: Vec<String>,
}

impl Locales {
    pub(super) fn collect(
        root: &SyntaxNode,
        uri: &str,
        index: Option<&swlsp_snippet::SnippetIndexer>,
    ) -> Result<Self, BoxError> {
        let mut bindings = Self::default();
        for node in root.children() {
            match node.kind() {
                JS_IMPORT_STATEMENT => {
                    let Some(source) = node.child_node_of_kind(JS_STRING) else {
                        continue;
                    };
                    let path = js::string_value(&source);
                    let Some((_, file)) = path.rsplit_once("/snippet/") else {
                        continue;
                    };
                    if !(path.starts_with("./") || path.starts_with("../"))
                        || file.is_empty()
                        || file.contains('/')
                        || node.child_token_of_kind(TK_OPEN_BRACE).is_some()
                        || node.child_token_of_kind(TK_OPERATOR).is_some()
                    {
                        continue;
                    }
                    let locale = if let Some(locale) = file.strip_suffix(".json") {
                        locale
                    } else if !file.contains('.')
                        && let Some(index) = index
                        && let Ok(source) = swlsp_uriutil::path(uri)
                        && index.has_admin_snippets(&filepath::join(&[
                            filepath::dir(&source),
                            format!("{path}.json"),
                        ]))?
                    {
                        file
                    } else {
                        continue;
                    };
                    if let Some(binding) = node.child_token_of_kind(TK_IDENTIFIER) {
                        bindings
                            .snippets
                            .insert(binding.text().to_owned(), locale.to_owned());
                    }
                }
                JS_VARIABLE_DECLARATION => {
                    let mut children = node.children();
                    let (Some(pattern), Some(value)) = (children.next(), children.next()) else {
                        continue;
                    };
                    if pattern.kind() != JS_OBJECT
                        || value.kind() != JS_IDENTIFIER
                        || trimmed(&value) != "Shopware"
                    {
                        continue;
                    }
                    if let Some(locale) = js::property(&pattern, "Locale")
                        && let Some(alias) = locale
                            .children()
                            .last()
                            .filter(|n| n.kind() == JS_IDENTIFIER)
                    {
                        bindings.aliases.push(trimmed(&alias));
                    }
                }
                _ => {}
            }
        }
        Ok(bindings)
    }

    /// A component can also bundle a dictionary by hand. Unlike module
    /// registration, require proof that a locale repeats an automatic import.
    pub(super) fn check_component(
        &self,
        call: &SyntaxNode,
        options: &SyntaxNode,
        result: &mut Vec<Problem>,
    ) {
        if self.snippets.is_empty() || !top_level_call(call) {
            return;
        }
        let Some(property) = js::property(options, "snippets") else {
            return;
        };
        let Some(map) = js::property_value(&property).filter(|v| v.kind() == JS_OBJECT) else {
            return;
        };
        for entry in js::properties(&map) {
            if let Some(locale) = js::property_name(&entry)
                && let Some(binding) =
                    js::property_value(&entry).filter(|v| v.kind() == JS_IDENTIFIER)
                && self.snippets.get(&trimmed(&binding)) == Some(&locale)
                && let Some(name) = js::property_name_node(&property)
            {
                result.push(problem(super::ADMIN_MODULE_SNIPPETS_CODE, &name,
                    "Shopware already loads imported snippet files. Remove duplicate locale entries from the component".into()));
                return;
            }
        }
    }

    pub(super) fn check(&self, call: &SyntaxNode, owner: &str, result: &mut Vec<Problem>) {
        if self.snippets.is_empty()
            || !(owner == "Shopware.Locale" || self.aliases.iter().any(|a| a == owner))
        {
            return;
        }
        if !top_level_call(call) || js::iter_arguments(call).count() != 2 {
            return;
        }
        let Some(locale) = literal_argument(call, 0) else {
            return;
        };
        let Some(binding) =
            js::argument_expression(call, 1).filter(|arg| arg.kind() == JS_IDENTIFIER)
        else {
            return;
        };
        if self.snippets.get(&trimmed(&binding)) == Some(&js::string_value(&locale))
            && let Some(callee) = js::call_callee(call)
        {
            result.push(problem(
                LOCALE,
                &callee,
                "Shopware already loads this JSON file from the snippet directory. Remove the duplicate registration".into(),
            ));
        }
    }
}

fn top_level_call(call: &SyntaxNode) -> bool {
    call.parent().is_some_and(|s| {
        s.kind() == JS_EXPRESSION_STATEMENT && s.parent().is_some_and(|p| p.kind() == JS_PROGRAM)
    })
}

pub(super) fn hooks(options: &SyntaxNode, vue3: bool, result: &mut Vec<Problem>) {
    for method in options.children().filter(|child| child.kind() == JS_METHOD) {
        let Some(hook) = js::method_name(&method) else {
            continue;
        };
        if vue3 && matches!(hook.as_str(), "beforeDestroy" | "destroyed") {
            let replacement = if hook == "beforeDestroy" {
                "beforeUnmount"
            } else {
                "unmounted"
            };
            if js::property(options, replacement).is_none()
                && let Some(name) = js::property_name_node(&method)
                && name.kind() == JS_IDENTIFIER
                && method
                    .child_node_of_kind(JS_BLOCK)
                    .is_some_and(|body| body.child_token_of_kind(TK_CLOSE_BRACE).is_some())
            {
                let mut finding = problem(
                    LEGACY,
                    &name,
                    format!("Vue 3 calls {replacement}() in place of {hook}()"),
                );
                finding.payload = Some(super::rewrite_payload(
                    &format!("Rename {hook} to {replacement}"),
                    &name,
                    replacement,
                ));
                result.push(finding);
            }
            continue;
        }
        if !matches!(hook.as_str(), "created" | "mounted") {
            continue;
        }
        let Some(body) = method.child_node_of_kind(JS_BLOCK) else {
            continue;
        };
        let mut statements = body.children();
        let Some(first) = statements.next() else {
            continue;
        };
        if body.child_token_of_kind(TK_CLOSE_BRACE).is_none()
            || (statements.next().is_none() && delegates(&first))
        {
            continue;
        }
        if let Some(name) = js::property_name_node(&method) {
            let mut finding = problem(
                HOOK,
                &name,
                format!(
                    "Move {hook}() logic into an overridable method such as {hook}Component() and call it from the hook"
                ),
            );
            finding.severity = Some(DiagnosticSeverity::HINT);
            result.push(finding);
        }
    }
}

fn delegates(statement: &SyntaxNode) -> bool {
    if !matches!(
        statement.kind(),
        JS_EXPRESSION_STATEMENT | JS_RETURN_STATEMENT
    ) {
        return false;
    }
    let mut expressions = statement.children();
    let Some(mut expr) = expressions.next() else {
        return false;
    };
    if expressions.next().is_some() {
        return false;
    }
    if expr.kind() == JS_UNARY_EXPRESSION
        && let Some(call) = expr.child_node_of_kind(JS_CALL_EXPRESSION)
    {
        expr = call;
    }
    expr.kind() == JS_CALL_EXPRESSION
        && js::call_name(&expr).is_some_and(|name| {
            name.strip_prefix("this.")
                .is_some_and(|method| !method.contains('.'))
        })
}

/// Only a failure handler whose entire body is one logging statement.
/// Rethrows, recovery, notifications and other side effects are left alone.
pub(super) fn log_only(call: &SyntaxNode, result: &mut Vec<Problem>) {
    let Some(parent) = call.parent() else { return };
    let handler = if parent.kind() == JS_EXPRESSION_STATEMENT
        && parent.children().count() == 1
        && parent.range_trimmed_trivia().start() == call.range_trimmed_trivia().start()
    {
        let Some(block) = parent.parent().filter(|b| {
            b.kind() == JS_BLOCK
                && b.children().count() == 1
                && b.child_token_of_kind(TK_CLOSE_BRACE).is_some()
        }) else {
            return;
        };
        let Some(owner) = block.parent() else { return };
        if owner.kind() == JS_EXPRESSION_STATEMENT {
            // The CST represents a try statement as a sequence of keywords
            // and blocks. Distinguish the catch body from try and finally.
            let keyword = owner
                .children_with_tokens()
                .take_while(|item| item.as_node() != Some(&block))
                .filter_map(|item| item.into_token())
                .filter(|token| token.kind() == TK_KEYWORD)
                .last();
            keyword.is_some_and(|k| k.text() == "catch")
        } else {
            promise_handler(&owner)
        }
    } else {
        parent.kind() == JS_ARROW_FUNCTION && promise_handler(&parent)
    };
    if handler && let Some(callee) = js::call_callee(call) {
        result.push(problem(LOG_ONLY, &callee,
            "This error handler only logs to the console. Notify the user, recover or propagate the error".into()));
    }
}

fn promise_handler(function: &SyntaxNode) -> bool {
    if !matches!(function.kind(), JS_FUNCTION | JS_ARROW_FUNCTION) {
        return false;
    }
    let Some(call) = function
        .parent()
        .filter(|p| p.kind() == JS_ARGUMENT)
        .and_then(|arg| arg.parent())
        .and_then(|list| list.parent())
    else {
        return false;
    };
    js::call_method_name(&call).as_deref() == Some("catch")
        && js::argument_expression(&call, 0).as_ref() == Some(function)
}
