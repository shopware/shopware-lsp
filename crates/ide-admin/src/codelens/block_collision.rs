//! Lenses naming the extensions that override the same block of an
//! Administration component.
//!
//! Shopware applies the overrides of a component one after the other, in the
//! order the extensions are loaded, which the source does not show. Each one
//! replaces the block, and only `{% parent %}` or `<sw-block-parent>` keeps what
//! was there before.

use std::sync::Arc;

use swlsp_admin::{
    AdminComponentIndexer, ComponentOverride, OverrideBlock, TemplateParseResult, TwigBlock,
    is_vue_override_path, parse_native_blocks, parse_native_extended_blocks,
    parse_native_override_blocks, parse_template_tree,
};
use swlsp_extension::ExtensionIndexer;
use swlsp_ide::codeaction::{is_administration_twig_path, is_administration_vue_path};
use swlsp_ide::codelens::{
    block_overrides_title, cancelled, related_lens, related_target, sort_related_code_lenses,
    unique_related_targets,
};
use swlsp_lsp::{CodeLensProvider, CodeLensRequest, Context, ProviderResult};
use swlsp_lsp_protocol as protocol;
use swlsp_syntax::{LineIndex, SyntaxNode};

use super::shared::{extension_name, protocol_range};

pub struct AdminBlockCollisionCodeLensProvider {
    components: Arc<AdminComponentIndexer>,
    extensions: Option<Arc<ExtensionIndexer>>,
}

impl AdminBlockCollisionCodeLensProvider {
    pub fn new(
        components: Arc<AdminComponentIndexer>,
        extensions: Option<Arc<ExtensionIndexer>>,
    ) -> Self {
        Self {
            components,
            extensions,
        }
    }
}

impl CodeLensProvider for AdminBlockCollisionCodeLensProvider {
    fn get_code_lenses(
        &self,
        ctx: &Context,
        request: &CodeLensRequest,
    ) -> ProviderResult<Vec<protocol::CodeLens>> {
        let path = swlsp_uriutil::path(&request.params.text_document.uri)?;
        let native = is_administration_vue_path(&path);
        if !native && !is_administration_twig_path(&path) {
            return Ok(Vec::new());
        }
        let Some(root) = request.document.root() else {
            return Ok(Vec::new());
        };
        let Some(component) = self
            .components
            .get_component_overrides_for_template(&path)?
        else {
            return Ok(Vec::new());
        };
        let own_extension = extension_name(self.extensions.as_deref(), &path)?;
        let mut others = Vec::new();
        for registration in component.others {
            cancelled(ctx)?;
            let extension = extension_name(self.extensions.as_deref(), &registration.file_path)?;
            if !extension.is_empty() && extension != own_extension {
                others.push((extension, registration));
            }
        }
        if others.is_empty() {
            return Ok(Vec::new());
        }
        let lines = request.document.line_index();
        let template = if native {
            native_template(&root, &path, lines)
        } else {
            parse_template_tree(&root, request.document.source(), lines)
        };
        let mut result: Vec<protocol::CodeLens> = template
            .blocks
            .iter()
            .filter_map(|block| {
                // A block inside another one is new in this override.
                let own = template
                    .override_blocks
                    .iter()
                    .find(|own| component.is_override && own.name == block.name);
                block_lens(block, own, &others)
            })
            .collect();
        sort_related_code_lenses(&mut result);
        Ok(result)
    }

    fn resolve_code_lens(
        &self,
        _ctx: &Context,
        lens: &protocol::CodeLens,
    ) -> ProviderResult<Option<protocol::CodeLens>> {
        Ok(Some(lens.clone()))
    }
}

/// The blocks of a `.vue` file: the ones an override replaces, or the ones a
/// component declares.
fn native_template(root: &SyntaxNode, path: &str, lines: &LineIndex) -> TemplateParseResult {
    if !is_vue_override_path(path) {
        return TemplateParseResult {
            blocks: parse_native_blocks(root, lines),
            ..Default::default()
        };
    }
    TemplateParseResult {
        blocks: parse_native_extended_blocks(root, lines),
        override_blocks: parse_native_override_blocks(root, path, lines),
        ..Default::default()
    }
}

fn block_lens(
    block: &TwigBlock,
    own: Option<&OverrideBlock>,
    others: &[(String, ComponentOverride)],
) -> Option<protocol::CodeLens> {
    let mut names = Vec::new();
    let mut targets = Vec::new();
    for (extension, registration) in others {
        if let Some(other) = registration
            .blocks
            .iter()
            .find(|other| other.name == block.name)
        {
            names.push((other.calls_parent, extension.as_str()));
            targets.push(related_target(
                &registration.template_path,
                i64::from(other.line),
            ));
        }
    }
    if names.is_empty() {
        return None;
    }
    Some(related_lens(
        protocol_range(&block.name_range),
        block_overrides_title(own.map(|own| own.calls_parent), names),
        unique_related_targets(targets),
    ))
}
