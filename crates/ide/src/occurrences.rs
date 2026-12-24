//! References, highlights and rename for names confined to one document.
use swlsp_language::LanguageId;
use swlsp_lsp::{
    Context, DocumentHighlightProvider, DocumentHighlightRequest, ProviderResult, ReferenceRequest,
    ReferencesProvider, RenameProvider, RenameRequest, SyntaxContext, protocol_range,
};
use swlsp_lsp_protocol::{
    DocumentHighlight, DocumentHighlightKind, Location, Position, TextEdit, WorkspaceEdit,
};
use swlsp_rewrite::Builder;
use swlsp_syntax::{LineIndex, TextRange};

use crate::reference::document_location;

pub struct Occurrence {
    pub range: TextRange,
    /// A write, excluded when Find References omits declarations.
    pub declaration: bool,
    /// Override the new name when renaming requires a syntax-specific edit.
    pub replacement: Option<String>,
}

impl Occurrence {
    pub fn declaration(range: TextRange) -> Self {
        Self {
            range,
            declaration: true,
            replacement: None,
        }
    }

    pub fn read(range: TextRange) -> Self {
        Self {
            range,
            declaration: false,
            replacement: None,
        }
    }
}

/// Resolve one binding in the live syntax tree. Return unique byte ranges in
/// source order, or `None` for an unrelated cursor or an unsafe rename.
/// The resolver owns scope, name validation and collision checks.
pub trait OccurrenceResolver: Send + Sync {
    const LANGUAGE: LanguageId;

    fn occurrences(
        &self,
        ctx: &Context,
        syntax: &SyntaxContext,
        offset: u32,
        rename_to: Option<&str>,
    ) -> Option<impl Iterator<Item = Occurrence>>;
}

/// Register for any subset of the three requests, or delegate from an
/// existing provider after it has ruled out a cross-document symbol.
pub struct OccurrenceProvider<R>(pub R);

impl<R: OccurrenceResolver> OccurrenceProvider<R> {
    fn resolve<'a>(
        &self,
        ctx: &Context,
        syntax: &'a SyntaxContext,
        position: Position,
        rename_to: Option<&str>,
    ) -> Option<(&'a LineIndex, impl Iterator<Item = Occurrence>)> {
        if syntax.language != Some(R::LANGUAGE) || ctx.is_cancelled() {
            return None;
        }
        let lines = syntax.line_index()?;
        let offset = lines.offset_utf16(position.line, position.character);
        Some((lines, self.0.occurrences(ctx, syntax, offset, rename_to)?))
    }
}

impl<R: OccurrenceResolver> ReferencesProvider for OccurrenceProvider<R> {
    fn get_references(
        &self,
        ctx: &Context,
        request: &ReferenceRequest,
    ) -> ProviderResult<Vec<Location>> {
        let Some((lines, found)) = self.resolve(ctx, request, request.params.position, None) else {
            return Ok(Vec::new());
        };
        let mut locations = Vec::new();
        for occurrence in found {
            ctx.check()?;
            if request.params.context.include_declaration || !occurrence.declaration {
                locations.push(document_location(request, lines, occurrence.range));
            }
        }
        Ok(locations)
    }
}

impl<R: OccurrenceResolver> DocumentHighlightProvider for OccurrenceProvider<R> {
    fn get_document_highlights(
        &self,
        ctx: &Context,
        request: &DocumentHighlightRequest,
    ) -> ProviderResult<Vec<DocumentHighlight>> {
        let Some((lines, found)) = self.resolve(ctx, request, request.params.position, None) else {
            return Ok(Vec::new());
        };
        let mut highlights = Vec::with_capacity(found.size_hint().0);
        for occurrence in found {
            ctx.check()?;
            highlights.push(DocumentHighlight {
                range: protocol_range(lines, occurrence.range),
                kind: Some(if occurrence.declaration {
                    DocumentHighlightKind::WRITE
                } else {
                    DocumentHighlightKind::READ
                }),
            });
        }
        Ok(highlights)
    }
}

impl<R: OccurrenceResolver> RenameProvider for OccurrenceProvider<R> {
    fn rename(
        &self,
        ctx: &Context,
        request: &RenameRequest,
    ) -> ProviderResult<Option<WorkspaceEdit>> {
        let next = &request.params.new_name;
        let Some((lines, found)) = self.resolve(ctx, request, request.params.position, Some(next))
        else {
            return Ok(None);
        };
        let mut builder = Builder::new(request.source());
        for occurrence in found {
            ctx.check()?;
            builder.replace_range(
                occurrence.range,
                occurrence.replacement.unwrap_or_else(|| next.clone()),
            )?;
        }
        let edits = builder
            .finish()?
            .into_iter()
            .map(|edit| TextEdit::new(protocol_range(lines, edit.range), edit.new_text))
            .collect::<Vec<_>>();
        if edits.is_empty() {
            return Ok(None);
        }
        let mut workspace = WorkspaceEdit::default();
        workspace
            .changes
            .insert(request.params.text_document.uri.clone(), edits);
        Ok(Some(workspace))
    }
}
