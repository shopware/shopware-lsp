//! Twig-local edits and an unambiguous attribute's PHP rename.
use super::{PhpTwigRenameProvider, php_twig_rename::renamed_twig_php_usage, protocol_range};
use std::sync::Arc;
use swlsp_lsp::{
    Context, ProviderResult, RenameProvider, RenameRequest, SyntaxContext, TextDocument,
};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_twig::{query, syntax::TWIG_LITERAL_NAME};
use swlsp_php_semantic::{Flags, SymbolKind};
use swlsp_syntax::SyntaxNodeExt as _;
use swlsp_twig::{
    PhpAccessResolver, php_usage_target_for_symbol, php_usages_in_document_for_target,
    twig_attribute_name,
};

impl PhpTwigRenameProvider {
    pub(super) fn rename_from_twig(
        &self,
        ctx: &Context,
        request: &RenameRequest,
    ) -> ProviderResult<Option<protocol::WorkspaceEdit>> {
        let (Some(root), Some(node), Some(lines)) =
            (&request.root, &request.node, request.line_index())
        else {
            return Ok(None);
        };
        let Some(name) = query::closest_node_of_kind(node, &[TWIG_LITERAL_NAME]) else {
            return Ok(None);
        };
        let next = &request.params.new_name;
        if !crate::completion::is_twig_identifier(next)
            || matches!(
                next.to_ascii_lowercase().as_str(),
                "true" | "false" | "null" | "none" | "loop" | "in" | "is" | "not" | "and" | "or"
            )
        {
            return Ok(None);
        }
        let uri = &request.params.text_document.uri;
        let path = swlsp_uriutil::path(uri)?;
        let resolver = PhpAccessResolver::new(self.php_index.as_ref(), self.index.as_deref())
            .for_document(root);
        let Some(resolution) = resolver.resolve_name(&path, root, &name) else {
            let Some(occurrences) = swlsp_twig::local_occurrences(root, &name, Some(next)) else {
                return Ok(None);
            };
            let mut builder = swlsp_rewrite::Builder::new(request.source());
            for occurrence in occurrences {
                if occurrence.shorthand {
                    builder.replace_range(
                        occurrence.range,
                        format!("{}: {next}", name.text_string().trim()),
                    )?;
                } else {
                    builder.replace_range(occurrence.range, next)?;
                }
            }
            let edits = builder
                .finish()?
                .into_iter()
                .map(|edit| {
                    protocol::TextEdit::new(protocol_range(lines, edit.range), edit.new_text)
                })
                .collect::<Vec<_>>();
            if edits.is_empty() {
                return Ok(None);
            }
            let mut edit = protocol::WorkspaceEdit::default();
            edit.changes.insert(uri.clone(), edits);
            return Ok(Some(edit));
        };
        let [member] = resolution.members.as_slice() else {
            return Ok(None);
        };
        // A union may expose this getter on just one of its alternatives.
        // Changing the shared Twig spelling would affect the others too.
        let receiver = &resolution.receiver;
        if receiver.kind() == swlsp_php_types::Kind::Union
            && receiver
                .arguments()
                .iter()
                .filter(|ty| ty.kind() != swlsp_php_types::Kind::Null)
                .count()
                != 1
        {
            return Ok(None);
        }
        let symbol = &member.symbol;
        if !matches!(symbol.kind, SymbolKind::Method | SymbolKind::Property)
            || symbol.flags.has(Flags::INTERNAL)
            || symbol.path.starts_with("phpstub://")
            || symbol.selection_range.is_empty()
        {
            return Ok(None);
        }
        let Some(target) = php_usage_target_for_symbol(resolver.snapshot(), symbol) else {
            return Ok(None);
        };
        let mut php_name = next.clone();
        let shortcut = twig_attribute_name(&symbol.name);
        if symbol.kind == SymbolKind::Method && !shortcut.is_empty() && shortcut == resolution.name
        {
            let Some(prefix) = symbol.name.get(..symbol.name.len() - shortcut.len()) else {
                return Ok(None);
            };
            if !next.starts_with(|c: char| c.is_ascii_lowercase()) {
                return Ok(None);
            }
            php_name = format!("{prefix}{}{}", next[..1].to_ascii_uppercase(), &next[1..]);
        }
        if !swlsp_twig::resolve_php_members(resolver.snapshot(), &resolution.receiver, next)
            .is_empty()
            || !swlsp_twig::resolve_php_members(
                resolver.snapshot(),
                &resolution.receiver,
                &php_name,
            )
            .is_empty()
        {
            return Ok(None);
        }
        let php_path = swlsp_uriutil::filepath::clean(&symbol.path);
        let php_uri = swlsp_uriutil::file_uri(&php_path);
        let open = self
            .server
            .iter()
            .flat_map(|s| s.open_documents())
            .find(|doc| {
                swlsp_uriutil::path(&doc.uri)
                    .is_ok_and(|p| swlsp_uriutil::filepath::clean(&p) == php_path)
            });
        let document = match open {
            Some(doc) => doc,
            None => {
                let Ok(source) = std::fs::read_to_string(&php_path) else {
                    return Ok(None);
                };
                Arc::new(TextDocument::new(&php_uri, &source, 0))
            }
        };
        let range = protocol_range(document.line_index(), symbol.selection_range);
        let text = document.source().get(
            usize::from(symbol.selection_range.start())..usize::from(symbol.selection_range.end()),
        );
        if text.is_none_or(|text| text.trim_start_matches('$') != symbol.name.as_str()) {
            return Ok(None);
        }
        let mut params = request.params.clone();
        params.text_document.uri = php_uri;
        params.position = range.start;
        params.new_name = php_name.clone();
        let syntax = SyntaxContext::new(document, range.start.line, range.start.character);
        let Some(mut edit) = self.rename(ctx, &RenameRequest { params, syntax })? else {
            return Ok(None);
        };
        // Replace persisted offsets for this file with the live document's ranges.
        let clean_twig = swlsp_uriutil::filepath::clean(&path);
        edit.changes.retain(|k, _| {
            !swlsp_uriutil::path(k).is_ok_and(|p| swlsp_uriutil::filepath::clean(&p) == clean_twig)
        });
        let mut builder = swlsp_rewrite::Builder::new(request.source());
        for usage in php_usages_in_document_for_target(&path, root, &resolver, &target, || {
            ctx.is_cancelled()
        }) {
            builder.replace_range(
                usage.range,
                renamed_twig_php_usage(&usage.access, symbol, &php_name),
            )?;
        }
        let edits = builder
            .finish()?
            .into_iter()
            .map(|edit| protocol::TextEdit::new(protocol_range(lines, edit.range), edit.new_text))
            .collect::<Vec<_>>();
        if !edits.iter().any(|e| {
            e.range == protocol_range(lines, name.range_trimmed_trivia()) && &e.new_text == next
        }) {
            return Ok(None);
        }
        edit.changes.insert(uri.clone(), edits);
        Ok(Some(edit))
    }
}
