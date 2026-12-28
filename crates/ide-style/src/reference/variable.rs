//! Usages of SCSS variables.

use std::sync::Arc;

use swlsp_lsp::{Context, ProviderResult, ReferenceRequest, ReferencesProvider};
use swlsp_lsp_protocol as protocol;
use swlsp_style::{Index, StyleArea, VariableOccurrence};
use swlsp_syntax::{LineIndex, SyntaxNode};
use swlsp_uriutil::filepath;

use crate::modules::{ModuleSource, location};
use crate::reference::{lower_ext, request_offset, sort_locations};
use crate::variables::DocumentVariables;

/// Finds the usages of a variable, from its declaration, from one of its
/// usages or from the `theme.json` field that configures it.
pub struct VariableReferenceProvider {
    index: Option<Arc<Index>>,
}

/// The declarations and the usages of one variable.
type Occurrences = (Vec<VariableOccurrence>, Vec<VariableOccurrence>);

impl VariableReferenceProvider {
    pub fn new(index: Option<Arc<Index>>) -> Self {
        Self { index }
    }
}

impl ReferencesProvider for VariableReferenceProvider {
    fn get_references(
        &self,
        _ctx: &Context,
        request: &ReferenceRequest,
    ) -> ProviderResult<Vec<protocol::Location>> {
        let (Some(index), Some(root), Some(lines), Some(offset)) = (
            &self.index,
            &request.root,
            request.line_index(),
            request_offset(request),
        ) else {
            return Ok(Vec::new());
        };
        let Ok(path) = swlsp_uriutil::path(&request.params.text_document.uri) else {
            return Ok(Vec::new());
        };
        let include_declaration = request.params.context.include_declaration;
        let occurrences = match lower_ext(&path).as_str() {
            ".scss" | ".vue" => in_stylesheet(index, &path, root, offset, include_declaration)?,
            ".json" => in_theme(index, &path, root, offset, include_declaration)?,
            _ => None,
        };
        let Some((declarations, usages)) = occurrences else {
            return Ok(Vec::new());
        };
        Ok(locations(declarations.iter().chain(&usages), &path, lines))
    }
}

fn in_stylesheet(
    index: &Index,
    path: &str,
    root: &SyntaxNode,
    offset: u32,
    include_declaration: bool,
) -> ProviderResult<Option<Occurrences>> {
    let variables = DocumentVariables::new(index, path, root);
    let Some(variable) = variables.variable_at(offset) else {
        return Ok(None);
    };
    let name = &variable.occurrence.name;
    let (mut declarations, usages) = match variables.source(&variable.target) {
        None => variables.local(&variable.target),
        Some(ModuleSource::BuiltIn) => return Ok(None),
        Some(_) if include_declaration => (variables.declarations(name)?, variables.usages(name)?),
        Some(_) => (Vec::new(), variables.usages(name)?),
    };
    if !include_declaration {
        declarations.clear();
    }
    Ok(Some((declarations, usages)))
}

/// The Storefront's usages of the variable the `theme.json` field at `offset`
/// sets.
fn in_theme(
    index: &Index,
    path: &str,
    root: &SyntaxNode,
    offset: u32,
    include_declaration: bool,
) -> ProviderResult<Option<Occurrences>> {
    if !filepath::base(path).eq_ignore_ascii_case("theme.json") {
        return Ok(None);
    }
    let Some(name) = swlsp_theme::scss_field_at(root, offset) else {
        return Ok(None);
    };
    let in_storefront = |occurrence: &VariableOccurrence| {
        StyleArea::of(&occurrence.file) != Some(StyleArea::Administration)
    };
    let mut declarations = Vec::new();
    if include_declaration {
        declarations = index.variable_declarations(&name)?;
        declarations.retain(in_storefront);
    }
    let mut usages = index.variable_usages(&name)?;
    usages.retain(in_storefront);
    Ok(Some((declarations, usages)))
}

fn locations<'a>(
    occurrences: impl Iterator<Item = &'a VariableOccurrence>,
    path: &str,
    lines: &LineIndex,
) -> Vec<protocol::Location> {
    let mut result: Vec<protocol::Location> = occurrences
        .map(|occurrence| {
            // A theme field has a line but no byte range.
            let current = if occurrence.range.end == 0 { "" } else { path };
            location(
                &occurrence.file,
                occurrence.range,
                (occurrence.start, occurrence.end),
                current,
                lines,
            )
        })
        .collect();
    sort_locations(&mut result);
    result
}
