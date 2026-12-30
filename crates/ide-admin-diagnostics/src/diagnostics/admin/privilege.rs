//! ACL privileges, block overrides and the start-tag walk.

use std::collections::{HashMap, HashSet};

use swlsp_admin::{
    AdminSymbolKind, ComponentRegistrationKind, TwigBlock, VueComponent, is_vue_override_path,
    native_block_references,
};
use swlsp_lsp::{BoxError, Context, Problem};
use swlsp_lsp_protocol::{DiagnosticSeverity, DiagnosticTag};
use swlsp_parser_twig::ast::{AstNode, TwigBlock as TwigBlockNode};
use swlsp_parser_twig::{query as twigquery, syntax as twigsyntax};
use swlsp_suggestion::similar;
use swlsp_syntax::{SyntaxNode, TextRange};

use super::analyzer::AdminAnalyzer;
use super::twig::AdminTwigDiagnosticDocument;
use super::{payload, string_array, text};
use crate::diagnostics::common::admin_nearby_suggestions;

impl AdminAnalyzer {
    pub(super) fn twig_privilege_diagnostics(
        &self,
        analysis: &AdminTwigDiagnosticDocument,
    ) -> Result<Vec<Problem>, BoxError> {
        let Some(indexer) = self.indexer() else {
            return Ok(Vec::new());
        };
        let references: Vec<_> = analysis
            .registry_references
            .iter()
            .filter(|reference| {
                reference.kind == AdminSymbolKind::Privilege && !reference.name.is_empty()
            })
            .collect();
        if references.is_empty() {
            return Ok(Vec::new());
        }
        let privileges = indexer.get_all_privileges()?;
        if privileges.is_empty() {
            return Ok(Vec::new());
        }
        let mut known = HashSet::new();
        let mut names = Vec::new();
        let mut has_project_privileges = false;
        for privilege in &privileges {
            if privilege.name.is_empty() {
                continue;
            }
            if !privilege.is_builtin() {
                has_project_privileges = true;
            }
            if !known.insert(privilege.name.clone()) {
                continue;
            }
            names.push(privilege.name.clone());
        }
        // Preserve the analyzer's fail-open behavior for an empty or
        // not-yet-built project index. The built-in administrator key remains
        // available to completion and hover without making it look like a
        // complete ACL registry.
        if !has_project_privileges {
            return Ok(Vec::new());
        }
        let mut diagnostics = Vec::new();
        for reference in references {
            if known.contains(&reference.name) {
                continue;
            }
            diagnostics.push(Problem {
                range: reference.range,
                message: format!(
                    "Administration privilege '{}' is not registered",
                    reference.name
                ),
                source: "shopware-lsp".into(),
                severity: Some(DiagnosticSeverity::WARNING),
                id: "admin.privilege.not-found".into(),
                payload: Some(payload(vec![
                    ("privilegeName", text(&reference.name)),
                    (
                        "suggestions",
                        string_array(similar(&reference.name, &names)),
                    ),
                ])),
                ..Problem::default()
            });
        }
        Ok(diagnostics)
    }

    /// Checks block overrides against the source registration's parent
    /// contract.
    pub(super) fn check_block_references(
        &self,
        root: &SyntaxNode,
        analysis: &AdminTwigDiagnosticDocument,
        diagnostics: &mut Vec<Problem>,
    ) {
        if is_vue_override_path(&analysis.template_path) {
            self.check_native_block_references(root, &analysis.template_path, diagnostics);
            return;
        }
        let Some(owner) = &analysis.live_owner else {
            return;
        };
        if owner.kind != ComponentRegistrationKind::Extend
            && owner.kind != ComponentRegistrationKind::Override
            && owner.extends_component.is_empty()
        {
            return;
        }
        let Some(indexer) = self.indexer() else {
            return;
        };
        let Ok(Some(parent)) = indexer.get_parent_component_for_template(&analysis.template_path)
        else {
            return;
        };
        let mut blocks: HashMap<String, TwigBlock> = HashMap::new();
        let mut names = Vec::new();
        for block in &parent.blocks {
            if block.name.is_empty() {
                continue;
            }
            blocks.insert(block.name.clone(), block.clone());
            names.push(block.name.clone());
        }
        let ineffective = match owner.kind {
            ComponentRegistrationKind::Override | ComponentRegistrationKind::Extend => {
                self.ineffective_block(root, owner, &parent)
            }
            _ => None,
        };
        find_block_tags(
            root,
            &parent,
            &blocks,
            &names,
            ineffective.as_ref(),
            diagnostics,
        );
    }

    /// The first block of a template of which Shopware uses nothing, because
    /// the component has none of its blocks.
    fn ineffective_block(
        &self,
        root: &SyntaxNode,
        owner: &VueComponent,
        parent: &VueComponent,
    ) -> Option<SyntaxNode> {
        let indexer = self.indexer()?;
        // An unresolved parent may have more blocks.
        if parent.blocks.is_empty()
            || !parent.extends_component.is_empty()
                && !matches!(
                    indexer.get_effective_component(&parent.extends_component),
                    Ok(Some(_))
                )
        {
            return None;
        }
        // Another extension may add the block, whichever comes first.
        let mut known = indexer
            .get_component_block_names(&parent.name, &owner.template_path)
            .ok()??;
        known.extend(parent.blocks.iter().map(|block| block.name.clone()));
        let is_override = owner.kind == ComponentRegistrationKind::Override;
        let mut blocks = twigquery::iterate_nodes(root, &[twigsyntax::TWIG_BLOCK])
            // Shopware looks for the outer blocks of an override only.
            .filter(|block| !is_override || !is_in_twig_tag(block));
        let first = blocks.next()?;
        let is_known = |block: &SyntaxNode| {
            twigquery::block_name(block).is_none_or(|name| known.contains(&name))
        };
        (!is_known(&first) && !blocks.any(|block| is_known(&block))).then_some(first)
    }

    /// Checks `<sw-block extends>` names. Unlike a Twig override, such a
    /// template cannot declare blocks, so Shopware never renders the content
    /// of a name the component does not have.
    fn check_native_block_references(
        &self,
        root: &SyntaxNode,
        template_path: &str,
        diagnostics: &mut Vec<Problem>,
    ) {
        let references = native_block_references(root);
        if references.is_empty() {
            return;
        }
        let Some(indexer) = self.indexer() else {
            return;
        };
        let Ok(Some(parent)) = indexer.get_parent_component_for_template(template_path) else {
            return;
        };
        // Without any block the template of the component is most likely not
        // known, and an unresolved parent may have more blocks.
        if parent.blocks.is_empty()
            || !parent.extends_component.is_empty()
                && !matches!(
                    indexer.get_effective_component(&parent.extends_component),
                    Ok(Some(_))
                )
        {
            return;
        }
        let names: Vec<String> = parent
            .blocks
            .iter()
            .map(|block| block.name.clone())
            .collect();
        for (name, range) in references {
            match parent.component_block(&name) {
                None => diagnostics.push(Problem {
                    range,
                    message: format!(
                        "Block '{name}' does not exist in component '{}', so its content is never rendered",
                        parent.name
                    ),
                    source: "shopware-lsp".into(),
                    severity: Some(DiagnosticSeverity::WARNING),
                    id: "admin.component.block-not-found".into(),
                    payload: Some(payload(vec![
                        ("blockName", text(&name)),
                        (
                            "suggestions",
                            string_array(admin_nearby_suggestions(&name, &names)),
                        ),
                    ])),
                    ..Problem::default()
                }),
                Some(block) => {
                    if let Some(note) = block_deprecation_note(&parent, block) {
                        diagnostics.push(deprecated_block_problem(&name, &note, range));
                    }
                }
            }
        }
    }

    pub(super) fn find_html_start_tags(
        &self,
        ctx: &Context,
        root: &SyntaxNode,
        source: &str,
        analysis: &mut AdminTwigDiagnosticDocument,
        diagnostics: &mut Vec<Problem>,
    ) -> Result<(), BoxError> {
        for start_tag in twigquery::iterate_nodes(root, &[twigsyntax::HTML_STARTING_TAG]) {
            if ctx.is_cancelled() {
                return Ok(());
            }
            self.check_component_slot_names(
                &start_tag,
                &analysis.template_path,
                analysis.live_owner.as_ref(),
                diagnostics,
            )?;
            self.check_component_props(root, source, &start_tag, analysis, diagnostics)?;
        }
        Ok(())
    }
}

fn is_in_twig_tag(node: &SyntaxNode) -> bool {
    node.ancestors().skip(1).any(|ancestor| {
        [
            twigsyntax::TWIG_BLOCK,
            twigsyntax::TWIG_IF,
            twigsyntax::TWIG_FOR,
        ]
        .contains(&ancestor.kind())
    })
}

fn find_block_tags(
    node: &SyntaxNode,
    parent: &VueComponent,
    valid_blocks: &HashMap<String, TwigBlock>,
    block_names: &[String],
    ineffective: Option<&SyntaxNode>,
    diagnostics: &mut Vec<Problem>,
) {
    let parent_name = &parent.name;
    for block_node in twigquery::iterate_nodes(node, &[twigsyntax::TWIG_BLOCK]) {
        let block_name = twigquery::block_name(&block_node).unwrap_or_default();
        let Some(name_token) =
            TwigBlockNode::cast(block_node.clone()).and_then(|block| block.name())
        else {
            continue;
        };
        if block_name.is_empty() {
            continue;
        }
        let Some(parent_block) = valid_blocks.get(&block_name) else {
            let suggestions = admin_nearby_suggestions(&block_name, block_names);
            let ineffective = ineffective == Some(&block_node);
            if suggestions.is_empty() && !ineffective {
                // Component.extend/override templates may introduce their
                // own extensibility blocks; absence from the parent is not
                // itself an error. Only a close parent-block spelling gives
                // enough evidence to report a likely typo.
                continue;
            }
            diagnostics.push(Problem {
                range: name_token.text_range(),
                message: if ineffective {
                    format!(
                        "Block '{block_name}' does not exist in component '{parent_name}', and \
                         neither does any other block of this template, so it has no effect"
                    )
                } else {
                    format!(
                        "Block '{block_name}' does not exist in parent component '{parent_name}'"
                    )
                },
                source: "shopware-lsp".into(),
                severity: Some(DiagnosticSeverity::WARNING),
                id: "admin.component.block-not-found".into(),
                payload: Some(payload(vec![
                    ("blockName", text(&block_name)),
                    ("suggestions", string_array(suggestions)),
                ])),
                ..Problem::default()
            });
            continue;
        };
        if let Some(note) = block_deprecation_note(parent, parent_block) {
            diagnostics.push(deprecated_block_problem(
                &block_name,
                &note,
                name_token.text_range(),
            ));
        }
    }
}

/// The note on `block`, or the one on its component: a deprecated component
/// takes all of its blocks with it.
fn block_deprecation_note(component: &VueComponent, block: &TwigBlock) -> Option<String> {
    if !block.deprecated.is_empty() {
        return Some(block.deprecated.clone());
    }
    (!component.deprecated.trim().is_empty()).then(|| {
        format!(
            "Component '{}' is deprecated: {}",
            component.name, component.deprecated
        )
    })
}

fn deprecated_block_problem(name: &str, deprecated: &str, range: TextRange) -> Problem {
    Problem {
        range,
        message: format!("Administration block '{name}' is deprecated: {deprecated}"),
        source: "shopware-lsp".into(),
        severity: Some(DiagnosticSeverity::HINT),
        id: "admin.component.deprecated-block".into(),
        tags: vec![DiagnosticTag::DEPRECATED],
        ..Problem::default()
    }
}
