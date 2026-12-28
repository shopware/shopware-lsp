//! Usages of SCSS mixins.

use std::sync::Arc;

use swlsp_lsp::{Context, ProviderResult, ReferenceRequest, ReferencesProvider};
use swlsp_lsp_protocol as protocol;
use swlsp_style::{Index, shares_style_area};

use crate::mixins::DocumentMixins;
use crate::modules::{ModuleSource, location};
use crate::reference::{lower_ext, request_offset, sort_locations};

/// Finds the `@include` rules of a mixin, from its definition or from one of
/// its includes.
pub struct MixinReferenceProvider {
    index: Option<Arc<Index>>,
}

impl MixinReferenceProvider {
    pub fn new(index: Option<Arc<Index>>) -> Self {
        Self { index }
    }
}

impl ReferencesProvider for MixinReferenceProvider {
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
        let mixins = DocumentMixins::new(index, &path, root);
        let name = match (mixins.definition_at(offset), mixins.include_at(offset)) {
            (Some(definition), _) => definition.name.clone(),
            (None, Some(include)) if mixins.source(include) != ModuleSource::BuiltIn => {
                include.usage.name.clone()
            }
            _ => return Ok(Vec::new()),
        };
        let mut result: Vec<protocol::Location> = mixins
            .usages(&name)?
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
                mixins
                    .definitions(&name)?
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
