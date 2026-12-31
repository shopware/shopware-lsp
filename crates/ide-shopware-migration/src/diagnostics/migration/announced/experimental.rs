//! Uses of classes whose successor is still experimental
//! (`ExperimentalReplacement`).

use std::collections::HashSet;

use swlsp_lsp::Context;
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_parser_php::query as phpquery;
use swlsp_php_resolver::{ImportKind, parse_use_declaration};
use swlsp_php_semantic::NameKind;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};
use swlsp_textutil::lowercase;

use super::super::api::php_use_target_range;
use super::super::bc_changes::{bc_changes, string_argument, type_source, version_label};
use super::super::node_text;
use super::exceptions::short;
use super::{EXPERIMENTAL_CODE, Run};

impl Run<'_> {
    /// Reports each such class once per file: at its import, or else where
    /// it is used first.
    pub(super) fn check_experimental_replacements(&mut self, ctx: &Context, source: &str) {
        let mut seen = HashSet::new();
        for declaration in phpquery::use_declarations(self.root) {
            for imported in parse_use_declaration(&node_text(&declaration)) {
                if imported.kind != ImportKind::Class {
                    continue;
                }
                if let Some(range) = php_use_target_range(&declaration, &imported.target, source) {
                    self.check_experimental(&imported.target, range, &declaration, &mut seen);
                }
            }
        }
        let semantic = self.semantic;
        let mut references: Vec<_> = semantic
            .references
            .iter()
            .filter(|reference| reference.kind == NameKind::Class)
            .collect();
        references.sort_by_key(|reference| reference.range.start());
        for reference in references {
            if ctx.is_cancelled() {
                return;
            }
            let Some(node) = self.root.node_at(reference.range.start()) else {
                continue;
            };
            let name = reference.qualified_names().first();
            let name = name.unwrap_or(&reference.name).to_string();
            self.check_experimental(&name, reference.range, &node, &mut seen);
        }
    }

    fn check_experimental(
        &mut self,
        name: &str,
        range: TextRange,
        node: &SyntaxNode,
        seen: &mut HashSet<String>,
    ) {
        let name = name.trim_matches('\\');
        if self.same_package(name) || !seen.insert(lowercase(name)) {
            return;
        }
        let Some(class) = self.class(name) else {
            return;
        };
        for (kind, attribute) in bc_changes(&class) {
            if kind != "experimentalreplacement" || self.staged(node, attribute) {
                continue;
            }
            let Some(label) = version_label(attribute) else {
                continue;
            };
            let successor = attribute
                .argument("replacement", 2)
                .and_then(type_source)
                .map_or_else(
                    || "a new feature".to_owned(),
                    |class| class.trim_matches('\\').to_owned(),
                );
            let feature = string_argument(attribute, "feature", 1)
                .map(|feature| format!(" (feature flag {feature})"))
                .unwrap_or_default();
            let mut message = format!(
                "Shopware {label}: {} is to be replaced by {successor}, which is still \
                 experimental{feature}. Nothing has to change yet",
                short(name)
            );
            if let Some(description) = string_argument(attribute, "description", 3) {
                message = format!("{message}. {description}");
            }
            self.add(EXPERIMENTAL_CODE, range, node, message);
            if let Some(problem) = self.problems.last_mut() {
                problem.severity = Some(DiagnosticSeverity::HINT);
            }
            return;
        }
    }
}
