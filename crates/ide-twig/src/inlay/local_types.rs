//! Short type hints at inferred local declarations in the visible range.
use std::sync::Arc;
use swlsp_language::LanguageId;
use swlsp_lsp::{Context, InlayHintProvider, InlayHintRequest, ProviderResult};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_twig::{query, syntax::*};
use swlsp_php_types::Kind;
use swlsp_syntax::SyntaxNodeExt as _;
use swlsp_twig::{PhpAccessResolver, TwigIndexer};

pub(crate) struct LocalTypes(pub Arc<TwigIndexer>, pub Option<swlsp_php::PhpIndex>);

impl InlayHintProvider for LocalTypes {
    fn get_inlay_hints(
        &self,
        ctx: &Context,
        request: &InlayHintRequest,
    ) -> ProviderResult<Vec<protocol::InlayHint>> {
        let doc = &request.document;
        if doc.language != Some(LanguageId::Twig) || ctx.is_cancelled() {
            return Ok(vec![]);
        }
        let (Some(root), Ok(path)) = (doc.root(), swlsp_uriutil::path(&doc.uri)) else {
            return Ok(vec![]);
        };
        let index = doc.line_index();
        let range = request.params.range;
        let offsets = index.offset_utf16(range.start.line, range.start.character)
            ..=index.offset_utf16(range.end.line, range.end.character);
        let mut resolver = None;
        let mut hints = Vec::new();
        for (step, header) in
            query::iterate_nodes(&root, &[TWIG_ASSIGNMENT, TWIG_FOR_BLOCK]).enumerate()
        {
            if (step & 63) == 0 && ctx.is_cancelled() {
                break;
            }
            for node in header.children().filter(|c| c.kind() == TWIG_LITERAL_NAME) {
                let end = u32::from(node.range_trimmed_trivia().end());
                if !offsets.contains(&end) {
                    continue;
                }
                let resolver = resolver.get_or_insert_with(|| {
                    PhpAccessResolver::for_suggestions(self.1.as_ref(), Some(&self.0))
                        .for_document(&root)
                });
                let ty = resolver.local_type(&path, &root, &node);
                if matches!(
                    ty.kind(),
                    Kind::Unknown | Kind::Mixed | Kind::Never | Kind::Error | Kind::Void
                ) {
                    continue;
                }
                let value = ty.to_string();
                let label = value
                    .split('|')
                    .map(|v| v.rsplit('\\').next().unwrap_or(v))
                    .collect::<Vec<_>>()
                    .join("|");
                if label.len() > 48 || value.contains('{') || value.contains('<') {
                    continue;
                }
                let tooltip = if label == value { String::new() } else { value };
                let (line, character) = index.position_utf16(end);
                hints.push(protocol::InlayHint {
                    position: protocol::Position { line, character },
                    kind: Some(protocol::InlayHintKind::TYPE),
                    label: format!(": {label}").into(),
                    tooltip,
                    ..Default::default()
                });
            }
        }
        Ok(hints)
    }
}
