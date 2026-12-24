//! DAL entity and field names.

mod filter;
mod script_criteria;
mod values;
mod writer;

use std::collections::BTreeSet;
use std::sync::Arc;

use swlsp_language::LanguageId;
use swlsp_lsp::{CompletionProvider, CompletionRequest, Context, effective_syntax_language};
use swlsp_lsp_protocol::{self as protocol, CompletionItemKind};
use swlsp_shopware_dal::{Definition, Index};
use swlsp_textutil::lowercase;

use super::{item, lower_ext, request_offset};
use crate::completion::common::{protocol_range, text_edit};
use crate::dal_criteria::CriteriaEntities;

pub struct DalCompletionProvider {
    pub(crate) criteria: CriteriaEntities,
}

impl DalCompletionProvider {
    pub fn new(index: Arc<Index>) -> Self {
        Self {
            criteria: CriteriaEntities::new(index),
        }
    }

    pub fn with_admin(mut self, admin: Option<Arc<swlsp_admin::AdminComponentIndexer>>) -> Self {
        self.criteria.admin = admin;
        self
    }

    fn definition_items(&self) -> Vec<protocol::CompletionItem> {
        let Ok(definitions) = self.criteria.index().definitions() else {
            return Vec::new();
        };
        definitions
            .into_iter()
            .map(|definition| item(definition.name, CompletionItemKind::CLASS, definition.class))
            .collect()
    }

    fn path_items(
        &self,
        ctx: &Context,
        request: &CompletionRequest,
    ) -> Option<Vec<protocol::CompletionItem>> {
        let lines = request.line_index()?;
        self.criteria
            .with_fields(ctx, request, request_offset(request)?, true, |site| {
                let mut items: Vec<_> = match site.owner() {
                    Some(owner) => field_items(owner, site.associations_only).collect(),
                    None => site
                        .snapshot
                        .suggestions(ctx, site.associations_only)
                        .iter()
                        .map(|field| {
                            let kind = if field.association {
                                CompletionItemKind::PROPERTY
                            } else {
                                CompletionItemKind::FIELD
                            };
                            item(field.name.clone(), kind, field.detail.clone())
                        })
                        .collect(),
                };
                let edit = protocol_range(site.segment.range, lines);
                for candidate in &mut items {
                    candidate.text_edit = Some(text_edit(edit, candidate.label.clone()));
                }
                items
            })
    }
}

fn field_items(
    definition: &Definition,
    associations_only: bool,
) -> impl Iterator<Item = protocol::CompletionItem> + '_ {
    let mut seen = BTreeSet::new();
    definition
        .fields
        .iter()
        .filter(move |field| !associations_only || field.association)
        .filter(move |field| seen.insert(field.name.as_str()))
        .map(|field| field_item(definition, field))
}

fn field_item(
    definition: &Definition,
    field: &swlsp_shopware_dal::Field,
) -> protocol::CompletionItem {
    let kind = if field.association {
        CompletionItemKind::PROPERTY
    } else {
        CompletionItemKind::FIELD
    };
    item(
        field.name.clone(),
        kind,
        format!("{} · {}", field.type_, definition.name),
    )
}

impl CompletionProvider for DalCompletionProvider {
    fn get_completions(
        &self,
        ctx: &Context,
        request: &CompletionRequest,
    ) -> Vec<protocol::CompletionItem> {
        let Some(node) = request.node.as_ref() else {
            return Vec::new();
        };
        let uri = &request.params.text_document.uri;
        match lower_ext(uri).as_str() {
            ".js" | ".ts" | ".vue" => {
                if lowercase(uri).ends_with(".vue")
                    && effective_syntax_language(Some(LanguageId::Vue), Some(node))
                        != Some(LanguageId::JavaScript)
                {
                    return Vec::new();
                }
                if swlsp_shopware_dal::is_js_entity_reference(node) {
                    return self.definition_items();
                }
                self.path_items(ctx, request)
                    .or_else(|| filter::js(&self.criteria, ctx, request))
                    .unwrap_or_default()
            }
            ".twig" => {
                if !swlsp_uriutil::filepath::to_slash(uri).contains("/Resources/scripts/") {
                    return Vec::new();
                }
                if swlsp_shopware_dal::is_twig_entity_reference(node) {
                    return self.definition_items();
                }
                if let Some(writer) = &self.criteria.writer
                    && let Some(offset) = request_offset(request)
                    && let Some(items) = writer::complete(writer, ctx, request, offset)
                {
                    return items;
                }
                self.criteria
                    .scripts
                    .as_ref()
                    .and_then(|scripts| {
                        script_criteria::complete(scripts, ctx, request)
                            .or_else(|| filter::twig(&self.criteria, ctx, request))
                    })
                    .unwrap_or_default()
            }
            ".php" => self
                .path_items(ctx, request)
                .or_else(|| filter::php(&self.criteria, ctx, request))
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    fn trigger_characters(&self) -> Vec<String> {
        ["'", "\"", "[", ",", ":", "|"].map(str::to_owned).to_vec()
    }
}
