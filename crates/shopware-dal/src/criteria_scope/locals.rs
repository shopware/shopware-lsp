//! Function-local Criteria bindings for one open document.
use std::collections::HashMap;
use swlsp_parser_js::{query as jsquery, syntax::*};
use swlsp_syntax::{SyntaxNode, TextRange};

use super::{binding_name, is_function_scope, scope_declares_parameter};

/// A second assignment makes the source ambiguous. Keep that distinct from
/// a parameter or a captured variable with no initializer in this function.
#[derive(Default)]
pub(super) struct Locals {
    by_scope: HashMap<Option<TextRange>, HashMap<String, Option<SyntaxNode>>>,
}

impl Locals {
    pub(super) fn collect(&mut self, statement: &SyntaxNode) {
        for target in statement.children() {
            if target.kind() != JS_IDENTIFIER {
                continue;
            }
            let next = std::iter::successors(target.next_sibling_or_token(), |s| {
                s.next_sibling_or_token()
            })
            .find(|s| !s.kind().is_trivia());
            if !next.is_some_and(|s| {
                s.kind() == TK_OPERATOR && s.as_token().is_some_and(|t| t.text() == "=")
            }) {
                continue;
            }
            let Some(name) = binding_name(&target) else {
                continue;
            };
            let scope = statement
                .ancestors()
                .find(is_function_scope)
                .map(|s| s.text_range());
            let value = target.next_sibling().filter(|value| {
                std::iter::successors(value.next_sibling_or_token(), |s| s.next_sibling_or_token())
                    .find(|s| !s.kind().is_trivia())
                    .is_none_or(|s| matches!(s.kind(), TK_COMMA | TK_SEMICOLON))
            });
            self.by_scope
                .entry(scope)
                .or_default()
                .entry(name)
                .and_modify(|entry| *entry = None)
                .or_insert(value);
        }
    }

    pub(super) fn get(&self, scope: Option<TextRange>, name: &str) -> Option<&Option<SyntaxNode>> {
        self.by_scope.get(&scope)?.get(name)
    }

    /// A callback may capture the Criteria, or declare its own with the same name.
    pub(super) fn visible(&self, scope: Option<TextRange>, site: &SyntaxNode, name: &str) -> bool {
        for inner in site.ancestors().filter(is_function_scope) {
            let range = Some(inner.text_range());
            if range == scope {
                return true;
            }
            if self.get(range, name).is_some() || scope_declares_parameter(&inner, name) {
                return false;
            }
        }
        scope.is_none()
    }

    pub(super) fn super_member(&self, scope: Option<TextRange>, name: &str) -> Option<String> {
        let value = self.get(scope, name)?.as_ref()?;
        if value.kind() != JS_CALL_EXPRESSION
            || jsquery::call_name(value).as_deref() != Some("this.$super")
        {
            return None;
        }
        let member = jsquery::string_value(&jsquery::string_argument(value, 0)?);
        (!member.is_empty()).then_some(member)
    }
}
