use std::sync::Arc;

use swlsp_lsp::{Context, DefinitionRequest, GotoDefinitionProvider};
use swlsp_lsp_protocol as protocol;
use swlsp_style::{Index, shares_style_area};

use crate::definition::common::{ext_lower, request_offset, request_uri};
use crate::mixins::DocumentMixins;
use crate::modules::{ModuleSource, location};

/// Goes from an `@include` to the `@mixin` it uses.
pub struct MixinDefinitionProvider {
    index: Option<Arc<Index>>,
}

impl MixinDefinitionProvider {
    pub fn new(index: Option<Arc<Index>>) -> Self {
        Self { index }
    }
}

impl GotoDefinitionProvider for MixinDefinitionProvider {
    fn get_definition(
        &self,
        _ctx: &Context,
        request: &DefinitionRequest,
    ) -> Vec<protocol::Location> {
        let (Some(index), Some(root), Some(lines), Some(offset)) = (
            &self.index,
            request.root.as_ref(),
            request.line_index(),
            request_offset(request),
        ) else {
            return Vec::new();
        };
        let Ok(path) = swlsp_uriutil::path(request_uri(request)) else {
            return Vec::new();
        };
        if !matches!(ext_lower(&path).as_str(), ".scss" | ".vue") {
            return Vec::new();
        }
        let mixins = DocumentMixins::new(index, &path, root);
        // A definition answers with itself, so that editors offer its usages.
        if let Some(own) = mixins.definition_at(offset) {
            return vec![location(
                &own.file,
                own.range,
                (own.start, own.end),
                &path,
                lines,
            )];
        }
        let Some(include) = mixins.include_at(offset) else {
            return Vec::new();
        };
        if mixins.source(include) == ModuleSource::BuiltIn {
            return Vec::new();
        }
        let Ok(definitions) = mixins.definitions(&include.usage.name) else {
            return Vec::new();
        };
        let mut targets = mixins.candidates(include, &definitions);
        if targets.is_empty() {
            // The module may forward the mixin from another file.
            targets = definitions
                .iter()
                .filter(|definition| shares_style_area(&definition.file, &path))
                .cloned()
                .collect();
        }
        targets
            .iter()
            .map(|target| {
                location(
                    &target.file,
                    target.range,
                    (target.start, target.end),
                    &path,
                    lines,
                )
            })
            .collect()
    }
}
