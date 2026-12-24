//! Track only responses the script demonstrably discards. A value reaching
//! any read, including a helper invocation, can escape to hook.setResponse.
use swlsp_parser_twig::{query, syntax::*};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};

use super::{SetIndex, literal_name, shadowed};
use crate::{is_variable_use, macros::direct_child};

pub struct UnusedResponse {
    pub range: TextRange,
    pub variable: Option<String>,
}

pub(super) fn unused(
    root: &SyntaxNode,
    member: &SyntaxNode,
    sets: &SetIndex,
) -> Option<UnusedResponse> {
    if literal_name(member).0 != "response" {
        return None;
    }
    let call = query::function_call_at(member)?;
    let (receiver, member_name) = super::method(&call)?;
    let name = literal_name(&member_name).0;
    if !matches!(name.as_str(), "json" | "redirect" | "render")
        || crate::accessor_member_name_node(&receiver)? != *member
        || member.ancestors().any(|a| a.kind() == TWIG_MACRO)
        || shadowed(sets, member, "hook")
        || call.descendants().any(|n| n.kind() == ERROR)
    {
        return None;
    }
    direct_child(&call, TWIG_ARGUMENTS)?.child_token_of_kind(TK_CLOSE_PARENTHESIS)?;
    let expr = call.parent().filter(|n| n.kind() == TWIG_EXPRESSION)?;
    let parent = expr.parent()?;
    if parent.kind() == TWIG_DO && crate::closed_tag(&parent) {
        return Some(UnusedResponse {
            range: call.range_trimmed_trivia(),
            variable: None,
        });
    }
    if parent.kind() != TWIG_ASSIGNMENT || parent.children().count() != 2 {
        return None;
    }
    let target = direct_child(&parent, TWIG_LITERAL_NAME)?;
    let variable = literal_name(&target).0;
    let set = parent.parent()?.parent().filter(|n| n.kind() == TWIG_SET)?;
    if variable == "hook" || !crate::closed_tag(&set) || used(root, sets, &set, &variable) {
        return None;
    }
    Some(UnusedResponse {
        range: set.range_trimmed_trivia(),
        variable: Some(variable),
    })
}

fn used(root: &SyntaxNode, sets: &SetIndex, set: &SyntaxNode, name: &str) -> bool {
    let Some(bindings) = sets.get(name) else {
        return true;
    };
    query::iterate_nodes(
        root,
        &[
            TWIG_LITERAL_NAME,
            TWIG_INCLUDE,
            SHOPWARE_TWIG_SW_INCLUDE,
            TWIG_EMBED,
            TWIG_FUNCTION_CALL,
            TWIG_LITERAL_HASH_KEY,
        ],
    )
    .filter(|node| node.text_range().start() >= set.text_range().end())
    .any(|node| {
        let read = match node.kind() {
            TWIG_LITERAL_NAME => {
                is_variable_use(&node)
                    && matches!(literal_name(&node).0.as_str(), n if n==name || n=="_context")
            }
            TWIG_FUNCTION_CALL => query::function_name(&node).as_deref() == Some("include"),
            TWIG_LITERAL_HASH_KEY => {
                node.parent()
                    .is_some_and(|pair| pair.child_token_of_kind(TK_COLON).is_none())
                    && literal_name(&node).0 == name
            }
            _ => node.child_token_of_kind(TK_ONLY).is_none(),
        };
        read && crate::locals::visible_sets(bindings, &node, name)
            .0
            .iter()
            .any(|binding| binding.set == *set)
    })
}
