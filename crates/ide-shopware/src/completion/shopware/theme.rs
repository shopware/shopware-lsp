//! Theme configuration keys.

use std::collections::HashSet;
use std::sync::Arc;

use swlsp_lsp::{CompletionProvider, CompletionRequest, Context};
use swlsp_lsp_protocol as protocol;
use swlsp_theme::ThemeConfigIndexer;

use super::lower_ext;
use crate::completion::common::{protocol_range, text_edit};

pub struct ThemeCompletionProvider {
    index: Arc<ThemeConfigIndexer>,
}

impl ThemeCompletionProvider {
    pub fn new(index: Arc<ThemeConfigIndexer>) -> Self {
        Self { index }
    }
}

fn label_item(label: String) -> protocol::CompletionItem {
    protocol::CompletionItem {
        label,
        ..Default::default()
    }
}

/// The range of the SCSS variable being typed.
fn typed_variable(request: &CompletionRequest) -> Option<protocol::Range> {
    let (root, lines) = (request.root.as_ref()?, request.line_index()?);
    let position = request.params.position;
    let offset = lines.offset_utf16(position.line, position.character);
    let typed = swlsp_parser_scss::query::typed_variable(root, offset.into())?;
    Some(protocol_range(typed.text_range(), lines))
}

/// Whether the name of a mixin or an extended class is being typed.
fn names_rule_target(request: &CompletionRequest) -> bool {
    let (Some(root), Some(lines)) = (&request.root, request.line_index()) else {
        return false;
    };
    let position = request.params.position;
    let offset = lines.offset_utf16(position.line, position.character);
    swlsp_parser_scss::query::is_rule_target(root, offset.into())
}

impl CompletionProvider for ThemeCompletionProvider {
    fn get_completions(
        &self,
        _ctx: &Context,
        request: &CompletionRequest,
    ) -> Vec<protocol::CompletionItem> {
        let Some(node) = request.node.as_ref() else {
            return Vec::new();
        };
        match lower_ext(&request.params.text_document.uri).as_str() {
            // The path of an import holds no variable.
            ".scss" if swlsp_parser_scss::query::is_import_url(node) => Vec::new(),
            ".scss" if names_rule_target(request) => Vec::new(),
            ".scss" => {
                let Ok(fields) = self.index.all_theme_config_fields() else {
                    return Vec::new();
                };
                // Editors disagree on whether `$` is part of a word, so a
                // typed one is replaced explicitly.
                let typed = typed_variable(request);
                let mut seen = HashSet::new();
                fields
                    .iter()
                    .filter(|field| field.scss && seen.insert(field.key.as_str()))
                    .map(|field| {
                        let mut item = label_item(format!("${}", field.key));
                        item.detail = field.value.clone();
                        item.text_edit = typed.map(|range| text_edit(range, item.label.clone()));
                        item
                    })
                    .collect()
            }
            ".twig" => {
                if !swlsp_parser_twig::query::string_in_function(node, &["theme_config"]) {
                    return Vec::new();
                }
                let Ok(themes) = self.index.theme_config_fields() else {
                    return Vec::new();
                };
                let mut seen = HashSet::new();
                themes
                    .iter()
                    .filter(|theme| seen.insert(theme.as_str()))
                    .map(|theme| label_item(theme.clone()))
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    fn trigger_characters(&self) -> Vec<String> {
        Vec::new()
    }
}
