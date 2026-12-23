//! Computed template names. Only the literal parts of a concatenation
//! participate in navigation. Never turn an expression into a rename range.
use crate::inference::{SetIndex, reaching_sets, set_index};
use crate::macros::direct_child;
use crate::reference::string_content_range;
use crate::{TemplateReference, TemplateReferenceKind, TwigIndexer};
use swlsp_parser_twig::{
    ast::{AstNode, TwigBinaryExpression},
    query,
    syntax::*,
};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt as _};

fn parts(node: &SyntaxNode, sets: &mut Option<SetIndex>, depth: u8) -> Option<String> {
    if depth > 24 {
        return None;
    }
    match node.kind() {
        TWIG_EXPRESSION | TWIG_PARENTHESES_EXPRESSION => {
            parts(&node.children().next()?, sets, depth + 1)
        }
        TWIG_LITERAL_STRING => {
            if !query::string_is_static(node) {
                return None;
            }
            let value = query::string_value(node)?;
            (!value.contains('*') && !value.contains("#{")).then_some(value)
        }
        TWIG_BINARY_EXPRESSION => {
            let binary = TwigBinaryExpression::cast(node.clone())?;
            if binary.operator()?.text().trim() != "~" {
                return None;
            }
            let mut it = node.children();
            let left = parts(&it.next()?, sets, depth + 1)?;
            let right = parts(&it.next()?, sets, depth + 1)?;
            Some(left + &right)
        }
        TWIG_LITERAL_NAME => {
            let root = node.ancestors().last()?;
            let name = node.text_string();
            let bindings = sets.get_or_insert_with(|| set_index(&root));
            if crate::LoopBinding::at(node).is_none()
                && let Some(all) = bindings.get(name.trim())
                && let (visible, true) = reaching_sets(all, node)
                && let [binding] = visible.as_slice()
                && let Some(value) = binding.value.as_ref()
                && let Some(literal) = direct_child(value, TWIG_LITERAL_STRING)
            {
                return parts(&literal, sets, depth + 1);
            }
            Some("*".into())
        }
        _ => Some("*".into()),
    }
}

fn computed(tag: &SyntaxNode, sets: &mut Option<SetIndex>) -> Option<(String, SyntaxNode)> {
    let expression = direct_child(tag, TWIG_EXPRESSION)?;
    direct_child(&expression, TWIG_BINARY_EXPRESSION)?;
    let pattern = parts(&expression, sets, 0)?;
    if pattern.is_empty() || pattern.starts_with('*') || pattern.matches('*').count() > 1 {
        return None;
    }
    let first = query::iterate_nodes(&expression, &[TWIG_LITERAL_STRING]).next()?;
    Some((pattern, first))
}

const TAGS: &[swlsp_syntax::Kind] = &[
    TWIG_INCLUDE,
    SHOPWARE_TWIG_SW_INCLUDE,
    TWIG_EMBED_STARTING_BLOCK,
];

pub fn computed_includes(path: &str, root: &SyntaxNode) -> Vec<TemplateReference> {
    let mut sets = None;
    query::iterate_nodes(root, TAGS)
        .filter_map(|tag| {
            let (template, literal) = computed(&tag, &mut sets)?;
            Some(TemplateReference {
                template,
                file_path: path.to_owned(),
                kind: if tag.kind() == TWIG_EMBED_STARTING_BLOCK {
                    TemplateReferenceKind::Embed
                } else {
                    TemplateReferenceKind::Include
                },
                range: string_content_range(&literal.text_string(), literal.text_range()),
            })
        })
        .collect()
}

pub fn include_pattern_at(node: &SyntaxNode) -> Option<String> {
    let literal = query::literal_string_at(node)?;
    let tag = query::closest_node_of_kind(&literal, TAGS)?;
    let expr = direct_child(&tag, TWIG_EXPRESSION)?;
    if !expr.text_range().contains_range(literal.text_range()) {
        return None;
    }
    computed(&tag, &mut None).map(|(name, _)| name)
}

pub fn include_matches(pattern: &str, name: &str) -> bool {
    let Some((prefix, suffix)) = pattern.split_once('*') else {
        return name == pattern;
    };
    name.strip_prefix(prefix)
        .and_then(|tail| tail.strip_suffix(suffix))
        .is_some_and(|middle| !middle.contains('/'))
}

impl TwigIndexer {
    pub fn matching_templates(&self, pattern: &str) -> swlsp_indexer::Result<Vec<String>> {
        let Some((prefix, _)) = pattern.split_once('*') else {
            return Ok(if self.get_twig_files_by_rel_path(pattern)?.is_empty() {
                vec![]
            } else {
                vec![pattern.to_owned()]
            });
        };
        self.matching_catalog(prefix, |name| include_matches(pattern, name))
    }
}
