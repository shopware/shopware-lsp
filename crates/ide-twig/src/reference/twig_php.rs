//! Twig usages of PHP declarations and Twig extension callables.

use std::sync::Arc;

use swlsp_lsp::{Context, ProviderResult, ReferenceRequest, ReferencesProvider};
use swlsp_lsp_protocol as protocol;
use swlsp_php::{PhpIndex, symbol_at};
use swlsp_textutil::eq_ignore_case;
use swlsp_twig::{
    TwigIndexer, extension_usage_at, extension_usages_in_document, php_usage_target_for_symbol,
};
use swlsp_uriutil::filepath;

use crate::reference::{
    FileLines, document_location, lower_ext, php_semantic_state, request_offset, sort_locations,
    unique_locations,
};

/// Adds typed Twig member and direct class-name usages to Find References
/// for PHP declarations.
pub struct TwigPhpReferenceProvider {
    index: Option<Arc<TwigIndexer>>,
    php: Option<PhpIndex>,
    server: Option<swlsp_lsp::WeakServer>,
}

impl TwigPhpReferenceProvider {
    pub fn new(index: Option<Arc<TwigIndexer>>, php: Option<PhpIndex>) -> Self {
        Self {
            index,
            php,
            server: None,
        }
    }

    pub fn with_server(mut self, server: swlsp_lsp::WeakServer) -> Self {
        self.server = Some(server);
        self
    }
}

impl ReferencesProvider for TwigPhpReferenceProvider {
    fn get_references(
        &self,
        ctx: &Context,
        request: &ReferenceRequest,
    ) -> ProviderResult<Vec<protocol::Location>> {
        let (Some(index), Some(php), Some(_), Some(_), Some(offset)) = (
            &self.index,
            &self.php,
            &request.document,
            &request.root,
            request_offset(request),
        ) else {
            return Ok(Vec::new());
        };
        let Ok(path) = swlsp_uriutil::path(&request.params.text_document.uri) else {
            return Ok(Vec::new());
        };
        match lower_ext(&path).as_str() {
            ".twig" => {
                let mut locations = twig_extension_references(index, request, &path, offset)?;
                locations.extend(twig_references(
                    ctx,
                    index,
                    php,
                    self.server.as_ref(),
                    request,
                    &path,
                )?);
                Ok(unique_sorted(locations))
            }
            ".php" => php_references(ctx, index, php, request, &path, offset),
            _ => Ok(Vec::new()),
        }
    }
}

fn php_location(
    overlaid: &[(String, Arc<swlsp_lsp::TextDocument>)],
    files: &mut FileLines,
    path: &str,
    range: swlsp_syntax::TextRange,
) -> Option<protocol::Location> {
    let clean = filepath::clean(path);
    if let Some((_, doc)) = overlaid.iter().find(|(p, _)| *p == clean) {
        return Some(protocol::Location {
            uri: doc.uri.clone(),
            range: swlsp_lsp::protocol_range(doc.line_index(), range),
        });
    }
    files.location(path, range)
}

fn twig_references(
    ctx: &Context,
    index: &TwigIndexer,
    php: &PhpIndex,
    server: Option<&swlsp_lsp::WeakServer>,
    request: &ReferenceRequest,
    path: &str,
) -> ProviderResult<Vec<protocol::Location>> {
    use swlsp_twig::{PhpAccessResolver, php_usages_in_document_for_target};
    let (Some(root), Some(node), Some(lines)) =
        (&request.root, &request.node, request.line_index())
    else {
        return Ok(vec![]);
    };
    let Some(name) = swlsp_parser_twig::query::closest_node_of_kind(
        node,
        &[swlsp_parser_twig::syntax::TWIG_LITERAL_NAME],
    ) else {
        return Ok(vec![]);
    };
    let include = request.params.context.include_declaration;
    let resolver = PhpAccessResolver::new(Some(php), Some(index)).for_document(root);
    let Some(resolution) = resolver.resolve_name(path, root, &name) else {
        return Ok(swlsp_twig::local_occurrences(root, &name, None)
            .unwrap_or_default()
            .into_iter()
            .filter(|o| include || !o.declaration)
            .map(|o| document_location(request, lines, o.range))
            .collect());
    };
    let mut snapshot = resolver.snapshot().clone();
    let mut overlaid = Vec::new();
    if let Some(server) = server {
        for doc in server.open_documents() {
            if doc.language != Some(swlsp_language::LanguageId::Php) {
                continue;
            }
            let Ok(doc_path) = swlsp_uriutil::path(&doc.uri) else {
                continue;
            };
            if let Ok(Some(state)) = swlsp_lsp_phpanalysis::for_document(php, &doc) {
                snapshot = snapshot.with_document(&state.document);
                overlaid.push((filepath::clean(&doc_path), doc));
            }
        }
    }
    let mut files = FileLines::default();
    let mut locations = Vec::new();
    let clean_path = filepath::clean(path);
    for member in resolution.members {
        if ctx.is_cancelled() {
            return Ok(vec![]);
        }
        let symbol = snapshot
            .symbol(member.symbol.id.as_str())
            .unwrap_or(member.symbol);
        let Some(target) = php_usage_target_for_symbol(&snapshot, &symbol) else {
            continue;
        };
        if include {
            locations.extend(php_location(
                &overlaid,
                &mut files,
                &symbol.path,
                super::symbol_range(&symbol),
            ));
        }
        for reference in snapshot.find_references_to(symbol.id.as_str()) {
            if ctx.is_cancelled() {
                return Ok(vec![]);
            }
            locations.extend(php_location(
                &overlaid,
                &mut files,
                &reference.path,
                swlsp_syntax::TextRange::new(
                    reference.range_start.into(),
                    reference.range_end.into(),
                ),
            ));
        }
        for reference in index.current_php_usages(&target, || ctx.is_cancelled())? {
            if filepath::clean(&reference.file_path) != clean_path {
                locations.extend(super::template_location(
                    index,
                    &mut files,
                    &reference.file_path,
                    reference.range,
                ));
            }
        }
        for usage in
            php_usages_in_document_for_target(path, root, &resolver, &target, || ctx.is_cancelled())
        {
            locations.push(document_location(request, lines, usage.range));
        }
    }
    Ok(locations)
}

fn php_references(
    ctx: &Context,
    index: &TwigIndexer,
    php: &PhpIndex,
    request: &ReferenceRequest,
    path: &str,
    offset: u32,
) -> ProviderResult<Vec<protocol::Location>> {
    let Some((document, snapshot)) = php_semantic_state(php, request, path) else {
        return Ok(Vec::new());
    };
    let Some(symbol) = symbol_at(&document, &snapshot, offset) else {
        return Ok(Vec::new());
    };
    let Some(target) = php_usage_target_for_symbol(&snapshot, &symbol) else {
        return Ok(Vec::new());
    };
    let mut files = FileLines::default();
    let mut locations = Vec::new();
    for reference in index.current_php_usages(&target, || ctx.is_cancelled())? {
        locations.extend(super::template_location(
            index,
            &mut files,
            &reference.file_path,
            reference.range,
        ));
    }
    for usage in index.get_extension_usages_for_php_symbol(php, &symbol)? {
        locations.extend(files.location(&usage.file_path, usage.range));
    }
    Ok(unique_sorted(locations))
}

fn twig_extension_references(
    index: &TwigIndexer,
    request: &ReferenceRequest,
    path: &str,
    offset: u32,
) -> ProviderResult<Vec<protocol::Location>> {
    let (Some(root), Some(line_index)) = (&request.root, request.line_index()) else {
        return Ok(Vec::new());
    };
    let Some(target) = extension_usage_at(path, root, offset) else {
        return Ok(Vec::new());
    };
    let clean_path = filepath::clean(path);
    let mut files = FileLines::default();
    let mut locations = Vec::new();
    for usage in index.get_extension_usages(target.kind, &target.name)? {
        if filepath::clean(&usage.file_path) == clean_path {
            continue;
        }
        locations.extend(files.location(&usage.file_path, usage.range));
    }
    for usage in extension_usages_in_document(path, root) {
        if usage.kind != target.kind || !eq_ignore_case(&usage.name, &target.name) {
            continue;
        }
        if filepath::clean(&usage.file_path) == clean_path {
            locations.push(document_location(request, line_index, usage.range));
        } else {
            locations.extend(files.location(&usage.file_path, usage.range));
        }
    }
    Ok(unique_sorted(locations))
}

fn unique_sorted(locations: Vec<protocol::Location>) -> Vec<protocol::Location> {
    let mut result = unique_locations(locations);
    sort_locations(&mut result);
    result
}
