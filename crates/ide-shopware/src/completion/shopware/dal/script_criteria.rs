//! Completion for the criteria accepted by the script repository facades.
use swlsp_lsp::{CompletionRequest, Context};
use swlsp_lsp_protocol::{CompletionItem, CompletionItemKind};
use swlsp_shopware_dal::request_criteria::TypedObject;
use swlsp_syntax::TextRange;
use swlsp_twig::LiteralCompletion;

use super::{field_items, item, request_offset};
use crate::completion::common::{protocol_range, text_edit};
use crate::script_criteria::{ObjectHint, ScriptCriteria, SiteKind};

pub(super) fn complete(
    scripts: &ScriptCriteria,
    ctx: &Context,
    request: &CompletionRequest,
) -> Option<Vec<CompletionItem>> {
    let offset = request_offset(request)?;
    if let Some(lookup) = scripts.aggregation_at(ctx, request, offset) {
        let edit = protocol_range(lookup.range, request.line_index()?);
        if edit.start.line != edit.end.line {
            return None;
        }
        return Some(
            lookup
                .results
                .iter()
                .take_while(|_| !ctx.is_cancelled())
                .map(|(name, result)| {
                    let text = if lookup.quoted {
                        name.clone()
                    } else {
                        format!("'{name}'")
                    };
                    let mut suggestion = item(name, CompletionItemKind::VALUE, result.class);
                    suggestion.text_edit = Some(text_edit(edit, text));
                    suggestion
                })
                .collect(),
        );
    }
    let criteria = scripts.at(ctx, request, offset)?;
    let site = criteria.site()?;
    let definition = site.definition;
    let mut items = match site.kind {
        SiteKind::Typed(hint) => object_items(hint),
        SiteKind::Names(names, detail) => {
            let kind = if criteria.position.key_hash.is_some() {
                CompletionItemKind::PROPERTY
            } else {
                CompletionItemKind::ENUM_MEMBER
            };
            names
                .iter()
                .map(|&name| item(name, kind, detail))
                .collect::<Vec<_>>()
        }
        SiteKind::Entity(definitions) => {
            let mut entities: Vec<_> = definitions
                .iter()
                .take_while(|_| !ctx.is_cancelled())
                .map(|d| item(&d.name, CompletionItemKind::CLASS, &d.class))
                .collect();
            entities.sort_by(|a, b| (&a.label, &a.detail).cmp(&(&b.label, &b.detail)));
            entities.dedup_by(|a, b| a.label == b.label);
            entities
        }
        SiteKind::Fields {
            associations_only,
            bucket_count,
            ..
        } => {
            let mut fields: Vec<_> = field_items(definition, associations_only)
                .take_while(|_| !ctx.is_cancelled())
                .collect();
            if bucket_count && !fields.iter().any(|item| item.label == "_count") {
                fields.push(item("_count", CompletionItemKind::FIELD, "Bucket count"));
            }
            fields
        }
    };
    apply_edits(
        request,
        &criteria.position,
        site.range,
        &mut items,
        matches!(
            site.kind,
            SiteKind::Fields {
                associations_only: true,
                ..
            }
        ),
    )?;
    Some(items)
}

fn object_items(hint: ObjectHint) -> Vec<CompletionItem> {
    match hint {
        ObjectHint::Type(object) => object
            .types()
            .iter()
            .filter_map(|&kind| {
                let keys = object.properties(kind)?;
                let detail = if keys.required.is_empty() {
                    format!("{} (optional)", keys.optional.join(", "))
                } else {
                    format!("Requires {}", keys.required.join(", "))
                };
                Some(item(kind, CompletionItemKind::ENUM_MEMBER, detail))
            })
            .collect(),
        ObjectHint::Properties(object, keys) => {
            let (required, optional) = match object {
                TypedObject::Filter => ("Required filter property", "Optional filter property"),
                TypedObject::Aggregation => (
                    "Required aggregation property",
                    "Optional aggregation property",
                ),
            };
            std::iter::once("type")
                .chain(keys.required.iter().copied())
                .map(|key| item(key, CompletionItemKind::PROPERTY, required))
                .chain(
                    keys.optional
                        .iter()
                        .map(|&key| item(key, CompletionItemKind::PROPERTY, optional)),
                )
                .collect()
        }
    }
}

/// Empty keys need delimiters. Existing keys and quoted values keep their
/// surrounding syntax, including the rest of a dotted path.
fn apply_edits(
    request: &CompletionRequest,
    position: &LiteralCompletion,
    range: TextRange,
    items: &mut Vec<CompletionItem>,
    associations_only: bool,
) -> Option<()> {
    let existing = position.supplied_keys();
    let edit = protocol_range(range, request.line_index()?);
    if edit.start.line != edit.end.line {
        return None;
    }
    let suffix = if position.key_hash.is_some() && !position.quoted && position.range.is_empty() {
        if associations_only { ": {}" } else { ": " }
    } else {
        ""
    };
    items.retain_mut(|candidate| {
        if existing.contains(&candidate.label) {
            return false;
        }
        let replacement = if position.quoted {
            candidate.label.clone()
        } else {
            format!("'{}'{suffix}", candidate.label)
        };
        candidate.text_edit = Some(text_edit(edit, replacement));
        true
    });
    Some(())
}
