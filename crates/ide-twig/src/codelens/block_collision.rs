//! Lenses naming the extensions that override the same block.
//!
//! Shopware renders one template of a view path and lets it extend the same
//! path of the next extension. Which extension comes first depends on what is
//! installed and on the theme, so the lenses claim no order.

use swlsp_ide::codelens::{
    block_overrides_title, related_lens, related_protocol_range, related_target, same_path,
    unique_related_targets,
};
use swlsp_lsp::ProviderResult;
use swlsp_lsp_protocol as protocol;
use swlsp_syntax::LineIndex;
use swlsp_twig::{TwigBlock, TwigFile, TwigIndexer, without_bundle};

pub(super) struct BlockCollisions<'a> {
    /// The templates of other extensions that extend the view path of the
    /// current template.
    others: Vec<&'a TwigFile>,
    /// The current template is such an override too, not the original.
    is_override: bool,
}

impl<'a> BlockCollisions<'a> {
    /// `same_name` are the other templates sharing a name with `current`.
    pub fn new(
        twig: &TwigIndexer,
        current: &TwigFile,
        names: &[String],
        same_name: &'a [TwigFile],
    ) -> ProviderResult<Self> {
        let extends_own_view = |file: &TwigFile| {
            let parent = without_bundle(&file.extends_file);
            !parent.is_empty() && names.iter().any(|name| without_bundle(name) == parent)
        };
        // The index knows the bundle class, the open document only its path.
        let bundle = twig
            .get_twig_file_by_path(&current.path)?
            .map_or_else(|| current.bundle_name.clone(), |file| file.bundle_name);
        Ok(Self {
            others: same_name
                .iter()
                .filter(|file| {
                    extends_own_view(file)
                        && !matches!(file.bundle_name.as_str(), "" | "unknown")
                        && file.bundle_name != bundle
                })
                .collect(),
            is_override: extends_own_view(current),
        })
    }

    pub fn contains(&self, path: &str) -> bool {
        self.others.iter().any(|file| same_path(&file.path, path))
    }

    pub fn code_lenses(&self, current: &TwigFile, lines: &LineIndex) -> Vec<protocol::CodeLens> {
        current
            .blocks
            .values()
            .filter(|block| !block.embedded)
            .filter_map(|block| {
                let others: Vec<(&TwigFile, &TwigBlock)> = self
                    .others
                    .iter()
                    .filter_map(|file| {
                        let other = file.blocks.get(&block.name)?;
                        (!other.embedded).then_some((*file, other))
                    })
                    .collect();
                if others.is_empty() {
                    return None;
                }
                let targets = others
                    .iter()
                    .map(|(file, block)| related_target(&file.path, block.line))
                    .collect();
                Some(related_lens(
                    related_protocol_range(block.name_range, lines),
                    block_overrides_title(
                        self.is_override.then_some(block.calls_parent),
                        others
                            .iter()
                            .map(|(file, block)| (block.calls_parent, file.bundle_name.as_str()))
                            .collect(),
                    ),
                    unique_related_targets(targets),
                ))
            })
            .collect()
    }
}
