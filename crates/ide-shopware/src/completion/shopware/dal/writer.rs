//! Keys and values in Twig app script writer payloads.
use swlsp_lsp::{CompletionRequest, Context};
use swlsp_lsp_protocol::{self as protocol, CompletionItemKind, InsertTextFormat};
use swlsp_shopware_dal::WriteType;
use swlsp_textutil::lowercase;
use swlsp_twig::{HashValueKind, hash_value_completion_at};

use super::{field_item, item, protocol_range, text_edit};
use crate::script_writer::{ScriptWriter, WriterSite, is_writer_script, row_target, writable};

fn keys(
    site: WriterSite,
    ctx: &Context,
    request: &CompletionRequest,
) -> Option<Vec<protocol::CompletionItem>> {
    let definition = site.snapshot.owner(&site.target)?;
    let range = protocol_range(site.position.range, request.line_index()?);
    if range.start.line != range.end.line {
        return None;
    }
    let properties = site.position.known_properties();
    let required = properties.as_ref().map_or_else(Vec::new, |properties| {
        site.snapshot
            .missing_inputs(definition, &site.target, &site.literals, properties, &[])
    });
    let mut supplied = properties.map_or_else(
        || site.position.supplied_keys(),
        |properties| {
            properties
                .into_iter()
                .filter(|(_, p)| p.key_range != site.position.range)
                .map(|(name, _)| name)
                .collect()
        },
    );
    let mut items = Vec::new();
    for field in &definition.fields {
        if ctx.is_cancelled() {
            return None;
        }
        if !writable(field, site.target.delete) || !supplied.insert(field.name.clone()) {
            continue;
        }
        let mut suggestion = field_item(definition, field);
        if !required.is_empty() {
            let missing = required.contains(&field.name.as_str());
            if missing {
                suggestion.detail = format!("Required · {}", suggestion.detail);
            }
            let rank = u8::from(!missing);
            suggestion.sort_text = format!("{rank}_{}", lowercase(&field.name));
        }
        let text = if site.position.insert_value {
            format!("'{}': ", field.name)
        } else {
            field.name.clone()
        };
        suggestion.text_edit = Some(text_edit(range, text));
        items.push(suggestion);
    }
    if !required.is_empty() {
        items.sort_by(|a, b| a.sort_text.cmp(&b.sort_text));
    }
    Some(items)
}

pub(super) fn complete(
    writer: &ScriptWriter,
    ctx: &Context,
    request: &CompletionRequest,
    offset: u32,
) -> Option<Vec<protocol::CompletionItem>> {
    if let Some(site) = writer.at(ctx, request, offset) {
        return keys(site, ctx, request);
    }
    let doc = request.document.as_ref()?;
    if ctx.is_cancelled() || !is_writer_script(doc) {
        return None;
    }
    let root = request.root.as_ref()?;
    let pos = hash_value_completion_at(root, offset)?;
    let (target, _) = row_target(ctx, root, &pos.hash)?;
    if target.delete {
        return None;
    }
    let snapshot = writer.snapshot(ctx, doc, std::iter::once(&target))?;
    let owner = snapshot.owner(&target)?;
    let mut fields = owner.fields.iter().filter(|field| field.name == pos.name);
    let field = fields.next()?;
    if fields.next().is_some() || !writable(field, false) {
        return None;
    }
    use HashValueKind::*;
    let (label, snippet) = match (field.write_type(), pos.kind) {
        (Some(WriteType::ToOne), Empty) | (Some(WriteType::ToMany), ArrayElement) => ("{}", "{$0}"),
        (Some(WriteType::ToMany), Empty) => ("[{}]", "[{$0}]"),
        (_, ArrayElement) => return None,
        _ => {
            return super::values::Edit::twig(&pos, super::values::Mode::Writer).items(
                ctx,
                request,
                &writer.catalog,
                owner,
                field,
            );
        }
    };
    let range = protocol_range(pos.range, request.line_index()?);
    let detail = format!("{}.{} · {}", owner.name, field.name, field.type_);
    let mut suggestion = item(label, CompletionItemKind::SNIPPET, detail);
    suggestion.sort_text = format!("0_{label}");
    suggestion.text_edit = Some(text_edit(range, snippet));
    suggestion.insert_text_format = Some(InsertTextFormat::SNIPPET);
    Some(vec![suggestion])
}
