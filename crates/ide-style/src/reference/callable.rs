//! Usages of SCSS mixins and functions.

use std::sync::Arc;

use swlsp_lsp::{Context, ProviderResult, ReferenceRequest, ReferencesProvider};
use swlsp_lsp_protocol as protocol;
use swlsp_style::{Index, shares_style_area};

use crate::callables::DocumentCallables;
use crate::modules::{ModuleSource, location};
use crate::reference::{lower_ext, request_offset, sort_locations};

/// Finds the `@include` rules of a mixin and the calls of a function, from
/// the definition or from one of them.
pub struct CallableReferenceProvider {
    index: Option<Arc<Index>>,
}

impl CallableReferenceProvider {
    pub fn new(index: Option<Arc<Index>>) -> Self {
        Self { index }
    }
}

impl ReferencesProvider for CallableReferenceProvider {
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
        if !matches!(lower_ext(&path).as_str(), ".scss" | ".vue") {
            return Ok(Vec::new());
        }
        let callables = DocumentCallables::new(index, &path, root);
        let (kind, name) = match (callables.definition_at(offset), callables.call_at(offset)) {
            (Some(definition), _) => (definition.kind, definition.name.clone()),
            (None, Some(call)) if callables.source(call) != ModuleSource::BuiltIn => {
                (call.usage.kind, call.usage.name.clone())
            }
            _ => return Ok(Vec::new()),
        };
        let mut result: Vec<protocol::Location> = callables
            .usages(kind, &name)?
            .iter()
            .map(|usage| {
                location(
                    &usage.file,
                    usage.range,
                    (usage.start, usage.end),
                    &path,
                    lines,
                )
            })
            .collect();
        if request.params.context.include_declaration {
            result.extend(
                callables
                    .definitions(kind, &name)?
                    .iter()
                    .filter(|definition| shares_style_area(&definition.file, &path))
                    .map(|definition| {
                        location(
                            &definition.file,
                            definition.range,
                            (definition.start, definition.end),
                            &path,
                            lines,
                        )
                    }),
            );
        }
        sort_locations(&mut result);
        Ok(result)
    }
}
