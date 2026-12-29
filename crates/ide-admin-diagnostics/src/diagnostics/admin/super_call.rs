//! `this.$super('name')` calls no overridden or extended component answers.

use swlsp_admin::{
    JavaScriptDocumentAnalysis, inline_component_registrations, owning_component_registration,
    super_member_name,
};
use swlsp_lsp::{Problem, TextDocument};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_parser_js::query as jsquery;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

use super::{AdminAnalyzer, payload, string_array, text};
use crate::diagnostics::common::{admin_nearby_suggestions, javascript_string_content_range};

impl AdminAnalyzer {
    /// Reports `this.$super('name')` when the component the file overrides
    /// or extends has no method or computed property `name`: the call throws
    /// at runtime.
    pub(super) fn super_call_diagnostics(
        &self,
        document: &TextDocument,
        analysis: &JavaScriptDocumentAnalysis,
    ) -> Vec<Problem> {
        let Some(indexer) = self.indexer() else {
            return Vec::new();
        };
        let super_calls: Vec<&SyntaxNode> = analysis
            .iterate_calls(&["this.$super"])
            .filter(|call| jsquery::string_argument(call, 0).is_some())
            .collect();
        if super_calls.is_empty() {
            return Vec::new();
        }
        let Ok(path) = swlsp_uriutil::path(&document.uri) else {
            return Vec::new();
        };
        let Ok(registrations) = indexer.get_derived_registrations_by_definition_path(&path) else {
            return Vec::new();
        };
        if registrations.is_empty() {
            return Vec::new();
        }
        let inline = inline_component_registrations(analysis);
        let mut diagnostics = Vec::new();
        for call in super_calls {
            let Some(registration) = owning_component_registration(call, &inline, &registrations)
            else {
                continue;
            };
            let Ok(Some(members)) = indexer.get_super_members(registration) else {
                continue;
            };
            if !members.complete {
                continue;
            }
            let Some(name_node) = jsquery::string_argument(call, 0) else {
                continue;
            };
            let written = jsquery::string_value(&name_node);
            let name = super_member_name(&written);
            if name.is_empty() || name == "$super" || members.names.contains(name) {
                continue;
            }
            let content = javascript_string_content_range(&name_node, document.source());
            let length = TextSize::from(u32::try_from(name.len()).unwrap_or(0));
            let range = if content.len() >= length {
                TextRange::new(content.start(), content.start() + length)
            } else {
                name_node.range_trimmed_trivia()
            };
            let known: Vec<String> = members.names.iter().cloned().collect();
            diagnostics.push(Problem {
                range,
                message: format!(
                    "Component '{}' has no method or computed property '{name}' for $super to call",
                    members.component
                ),
                source: "shopware-lsp".into(),
                severity: Some(DiagnosticSeverity::WARNING),
                id: "admin.component.unknown-super-member".into(),
                payload: Some(payload(vec![
                    ("memberName", text(name)),
                    ("componentName", text(&members.component)),
                    (
                        "suggestions",
                        string_array(admin_nearby_suggestions(name, &known)),
                    ),
                ])),
                ..Problem::default()
            });
        }
        diagnostics
    }
}
