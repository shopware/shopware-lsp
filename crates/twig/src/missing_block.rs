//! Block overrides whose block no parent template has.
//!
//! Twig renders a block written at the top level of an extending template
//! only where a parent declares or calls a block of that name. Once the
//! parent drops it, the override stays valid Twig and silently disappears.

use std::collections::{BTreeSet, HashSet};

use serde::{Deserialize, Serialize};
use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax::{
    ROOT, SHOPWARE_TWIG_SW_EXTENDS, TWIG_BLOCK, TWIG_EMBED, TWIG_EXTENDS, TWIG_FUNCTION_CALL,
    TWIG_LITERAL_STRING, TWIG_USE,
};
use swlsp_syntax::SyntaxNode;

use crate::VersioningService;
use crate::parser::{TwigBlockHash, TwigFile};
use crate::path::{clean, is_upstream_template, same_path, without_bundle};
use crate::reference::{
    TemplateReferenceKind, normalize_template_reference, twig_template_target_groups,
};

/// More templates than any real inheritance hierarchy has. Reaching it means
/// the parents are not fully known.
const MAXIMUM_PARENT_TEMPLATES: usize = 64;

/// What a template renders besides the blocks it declares.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockLinks {
    /// Templates whose blocks `use` imports.
    pub uses: Vec<String>,
    /// Names passed to `block()` or `sw_block()`.
    pub calls: BTreeSet<String>,
    /// A parent, an import or a called block is computed at runtime.
    pub dynamic: bool,
}

pub(crate) fn block_links(root: &SyntaxNode) -> BlockLinks {
    let mut links = BlockLinks::default();
    let mut extends = false;
    for node in twigquery::iterate_nodes(
        root,
        &[
            TWIG_EXTENDS,
            SHOPWARE_TWIG_SW_EXTENDS,
            TWIG_USE,
            TWIG_FUNCTION_CALL,
        ],
    ) {
        if node.kind() == TWIG_USE {
            match node
                .children()
                .find(|child| child.kind() == TWIG_LITERAL_STRING)
                .and_then(|name| twigquery::string_value(&name))
            {
                Some(name) => links.uses.push(normalize_template_reference(&name)),
                None => links.dynamic = true,
            }
        } else if node.kind() == TWIG_FUNCTION_CALL {
            if !matches!(
                twigquery::function_name(&node).as_deref(),
                Some("block" | "sw_block")
            ) {
                continue;
            }
            match twigquery::string_argument(&node, 0)
                .filter(twigquery::string_is_static)
                .and_then(|name| twigquery::string_value(&name))
            {
                Some(name) => {
                    links.calls.insert(name);
                }
                None => links.dynamic = true,
            }
        } else {
            extends = true;
        }
    }
    if extends {
        links.dynamic |= !twig_template_target_groups(root).iter().any(|group| {
            group.kind == TemplateReferenceKind::Extends && group.exact && group.targets.len() == 1
        });
    }
    links
}

/// Whether a block is written directly in the template, not inside another
/// block, an embed or a capture that renders it in place.
pub(crate) fn is_top_level(block: &SyntaxNode) -> bool {
    block.parent().is_some_and(|parent| parent.kind() == ROOT)
}

/// Whether a block is written inside an `embed`.
pub(crate) fn is_embedded(block: &SyntaxNode) -> bool {
    block.ancestors().any(|node| node.kind() == TWIG_EMBED)
}

/// Whether a block calls `parent()` for itself. A call inside a nested block
/// renders the parent of that block instead.
pub(crate) fn calls_parent(block: &SyntaxNode) -> bool {
    twigquery::iterate_nodes(block, &[TWIG_FUNCTION_CALL])
        .into_iter()
        .any(|call| {
            twigquery::function_name(&call).as_deref() == Some("parent")
                && twigquery::closest_node_of_kind(&call, &[TWIG_BLOCK]).as_ref() == Some(block)
        })
}

impl TwigFile {
    /// Whether the template itself renders the block, rather than only
    /// overriding one of its parent.
    fn renders_block(&self, name: &str) -> bool {
        self.links.calls.contains(name)
            || self
                .blocks
                .get(name)
                .is_some_and(|block| self.extends_file.is_empty() || !block.top_level)
    }
}

impl VersioningService {
    /// The names of the blocks `file` overrides although no parent template
    /// has them. Empty when a parent is missing or computed at runtime.
    ///
    /// Every template sharing a parent's view path counts as a parent: which
    /// of them take part, and in which order, depends on the extensions and
    /// the theme active in the shop.
    pub fn missing_block_overrides(
        &self,
        file: &TwigFile,
    ) -> swlsp_store::Result<BTreeSet<String>> {
        let mut missing: BTreeSet<String> = file
            .blocks
            .values()
            .filter(|block| block.top_level && !file.links.calls.contains(&block.name))
            .map(|block| block.name.clone())
            .collect();
        if missing.is_empty() || file.extends_file.is_empty() {
            return Ok(BTreeSet::new());
        }
        let Some(parents) = self.parent_templates(file)? else {
            return Ok(BTreeSet::new());
        };
        missing.retain(|name| !parents.iter().any(|parent| parent.renders_block(name)));
        Ok(missing)
    }

    /// Every template `file` can inherit blocks from, or `None` when they are
    /// not all known.
    fn parent_templates(&self, file: &TwigFile) -> swlsp_store::Result<Option<Vec<TwigFile>>> {
        let Some(index) = self.index() else {
            return Ok(None);
        };
        if file.links.dynamic {
            return Ok(None);
        }
        let mut parents: Vec<TwigFile> = Vec::new();
        let mut paths = HashSet::from([clean(&file.path)]);
        let mut views = HashSet::new();
        let mut pending = linked_templates(file);
        while let Some(template) = pending.pop() {
            let view = without_bundle(&template);
            if !views.insert(view.to_owned()) {
                continue;
            }
            let mut files = index.get_twig_files_by_rel_path(view)?;
            files.extend(index.get_twig_files_by_rel_path(&template)?);
            // Overrides extend their own view path. Without a template that
            // does not, the original is not part of the workspace.
            let mut original = false;
            for candidate in files {
                if same_path(&candidate.path, &file.path) {
                    continue;
                }
                original |= without_bundle(&candidate.extends_file) != view;
                if !paths.insert(clean(&candidate.path)) {
                    continue;
                }
                if candidate.links.dynamic || parents.len() == MAXIMUM_PARENT_TEMPLATES {
                    return Ok(None);
                }
                pending.extend(linked_templates(&candidate));
                parents.push(candidate);
            }
            if !original {
                return Ok(None);
            }
        }
        Ok(Some(parents))
    }

    /// Where a block missing from the parents of `file` may have moved: the
    /// other templates of the same or an upstream package that render a block
    /// of this name themselves.
    pub fn block_origins(
        &self,
        file: &TwigFile,
        block_name: &str,
    ) -> swlsp_store::Result<Vec<TwigBlockHash>> {
        let Some(index) = self.index() else {
            return Ok(Vec::new());
        };
        let mut origins = Vec::new();
        for hash in index.get_twig_block_hashes(block_name)? {
            if !same_path(&hash.absolute_path, &file.path)
                && (hash.bundle_name == file.bundle_name
                    || is_upstream_template(&hash.absolute_path))
                && index
                    .get_twig_file_by_path(&hash.absolute_path)?
                    .is_some_and(|file| file.renders_block(block_name))
            {
                origins.push(hash);
            }
        }
        origins.sort_by(|left, right| left.absolute_path.cmp(&right.absolute_path));
        Ok(origins)
    }
}

fn linked_templates(file: &TwigFile) -> Vec<String> {
    let mut templates = file.links.uses.clone();
    if !file.extends_file.is_empty() {
        templates.push(file.extends_file.clone());
    }
    templates
}
