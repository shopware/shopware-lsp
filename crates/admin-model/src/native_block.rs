//! `<sw-block>` extension points of Vue single file components.
//!
//! The build takes the component from the file name: `sw-card.vue` and
//! `sw-card/index.vue` are the component `sw-card`, `sw-card.override.vue`
//! and `sw-card/index.override.vue` override it without a registration call.
//! A component declares a block with `<sw-block name>`, and an override
//! replaces it with `<sw-block extends>`.

use swlsp_parser_twig::ast::AstNode;
use swlsp_uriutil::filepath;

use crate::*;

const BLOCK_TAG: &str = "sw-block";
const PARENT_TAG: &str = "sw-block-parent";
const OVERRIDE_SUFFIX: &str = ".override.vue";

/// Whether `path` is an override of the component its name spells.
pub fn is_vue_override_path(path: &str) -> bool {
    path.ends_with(OVERRIDE_SUFFIX)
}

/// The component a `.vue` file declares or overrides.
pub fn vue_component_name(path: &str) -> String {
    let base = filepath::base(path);
    let name = base
        .strip_suffix(OVERRIDE_SUFFIX)
        .or_else(|| base.strip_suffix(".vue"))
        .unwrap_or(&base);
    if name == "index" {
        return filepath::base(&filepath::dir(path));
    }
    name.to_owned()
}

/// Whether the Shopware build adds the prop to `<sw-block>` itself, so nobody
/// writes it.
pub fn is_build_provided_prop(name: &str) -> bool {
    name.starts_with("swInternal")
}

/// The blocks a component declares with `<sw-block name>`.
pub fn parse_native_blocks(root: &SyntaxNode, line_index: &LineIndex) -> Vec<TwigBlock> {
    blocks_named_by(root, "name", line_index)
}

/// The blocks an override names with `<sw-block extends>`, with the source
/// ranges of the override.
pub fn parse_native_extended_blocks(root: &SyntaxNode, line_index: &LineIndex) -> Vec<TwigBlock> {
    blocks_named_by(root, "extends", line_index)
}

fn blocks_named_by(
    root: &SyntaxNode,
    attribute: &'static str,
    line_index: &LineIndex,
) -> Vec<TwigBlock> {
    let mut seen = HashSet::new();
    block_tags(root, attribute)
        .filter(|(_, name, _)| seen.insert(name.clone()))
        .map(|(_, name, range)| {
            let (line, name_range) =
                utf16_source_range(line_index, u32::from(range.start()), u32::from(range.end()));
            TwigBlock {
                name,
                line: line + 1,
                name_range,
                ..Default::default()
            }
        })
        .collect()
}

/// The blocks the override at `file_path` replaces with `<sw-block extends>`.
pub fn parse_native_override_blocks(
    root: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
) -> Vec<OverrideBlock> {
    let mut seen = HashSet::new();
    block_tags(root, "extends")
        .filter(|(_, name, _)| seen.insert(name.clone()))
        .map(|(tag, name, range)| {
            let (line, _) = line_index.position(u32::from(range.start()));
            OverrideBlock {
                name,
                line: line + 1,
                calls_parent: tag
                    .html_tag()
                    .is_some_and(|element| has_tag(element.syntax(), PARENT_TAG)),
                file_path: file_path.to_owned(),
            }
        })
        .collect()
}

/// Every `<sw-block extends>` name of a template with its range.
pub fn native_block_references(root: &SyntaxNode) -> Vec<(String, TextRange)> {
    block_tags(root, "extends")
        .map(|(_, name, range)| (name, range))
        .collect()
}

/// The `<sw-block extends>` value `offset` is in, which may still be empty.
pub fn native_block_reference_at(node: &SyntaxNode, offset: u32) -> Option<(String, TextRange)> {
    let attribute = twigast::HtmlAttribute::cast(twigquery::html_attribute_at(node)?)?;
    if !attribute_is(&attribute, "extends") {
        return None;
    }
    let tag = twigast::HtmlStartingTag::cast(twigquery::starting_html_tag_at(node)?)?;
    if tag.name()?.text() != BLOCK_TAG {
        return None;
    }
    let value = attribute.value()?.syntax().range_trimmed_trivia();
    if offset <= u32::from(value.start()) || offset > u32::from(value.end()) {
        return None;
    }
    let Some((name, range)) = static_html_attribute_value_range(&attribute) else {
        return Some((String::new(), slot_text_range(offset, offset)));
    };
    (offset >= u32::from(range.start()) && offset <= u32::from(range.end()))
        .then_some((name, range))
}

fn block_tags(
    root: &SyntaxNode,
    attribute: &'static str,
) -> impl Iterator<Item = (twigast::HtmlStartingTag, String, TextRange)> {
    twigquery::iterate_nodes(root, &[twigsyntax::HTML_STARTING_TAG]).filter_map(move |node| {
        let tag = twigast::HtmlStartingTag::cast(node)?;
        if tag.name()?.text() != BLOCK_TAG {
            return None;
        }
        let (name, range) = tag
            .attributes()
            .find(|candidate| attribute_is(candidate, attribute))
            .and_then(|found| static_html_attribute_value_range(&found))?;
        Some((tag, name, range))
    })
}

fn has_tag(node: &SyntaxNode, name: &str) -> bool {
    twigquery::iterate_nodes(node, &[twigsyntax::HTML_STARTING_TAG])
        .filter_map(twigast::HtmlStartingTag::cast)
        .any(|tag| tag.name().is_some_and(|token| token.text() == name))
}

fn attribute_is(attribute: &twigast::HtmlAttribute, name: &str) -> bool {
    twigquery::html_attribute_name(attribute.syntax()).as_deref() == Some(name)
}
