//! Members behind a component member, such as `this.product.name`.

use crate::*;

/// The member access at a JavaScript node.
#[derive(Clone, Debug, Default)]
pub struct JavascriptMemberAccess {
    /// The accessed name; empty for an incomplete `this.product.`.
    pub name: String,
    pub receiver_type: String,
    /// What the receiver offers.
    pub members: Vec<TwigVueMember>,
}

impl JavascriptMemberAccess {
    pub fn member(&self) -> Option<&TwigVueMember> {
        self.members.iter().find(|member| member.name == self.name)
    }
}

/// The receiver and the name of the member access at `node`. `None` when
/// `node` belongs to the receiver.
fn member_access(node: &SyntaxNode) -> Option<(String, String)> {
    let member = jsquery::member_expression_at(node)?;
    let receiver = member.children().next()?;
    if *node != member && javascript_node_within(node, &receiver) {
        return None;
    }
    let text = javascript_trimmed_node_text(&member);
    let receiver = javascript_trimmed_node_text(&receiver);
    let rest = text.strip_prefix(receiver.as_str())?.trim_start();
    let name = rest
        .strip_prefix("?.")
        .or_else(|| rest.strip_prefix('.'))?
        .trim();
    name.bytes()
        .all(is_vue_identifier_part)
        .then(|| (receiver, name.to_owned()))
}

impl AdminComponentIndexer {
    /// The member access at `node` in the component script `path` when it
    /// goes through a member of the component. `None` for a direct
    /// `this.member`, any other receiver and one of unknown type.
    pub fn resolve_this_member_access(
        &self,
        path: &str,
        node: &SyntaxNode,
    ) -> IndexResult<Option<JavascriptMemberAccess>> {
        let Some((receiver, name)) = member_access(node) else {
            return Ok(None);
        };
        if vue_static_this_expression(&receiver).is_none_or(|segments| segments.is_empty()) {
            return Ok(None);
        }
        let mut result = JavascriptMemberAccess {
            name,
            ..Default::default()
        };
        for component in self.get_components_by_definition_path(path)? {
            let (resolved, found) =
                self.resolve_component_expression_type(&component, &receiver, path)?;
            if !found {
                continue;
            }
            let shape = self.resolve_vue_type(&resolved.type_, &resolved.context_path, &[])?;
            result.members = merge_twig_vue_members(&result.members, &shape.members);
            if result.receiver_type.is_empty() {
                result.receiver_type = resolved.type_;
            }
        }
        Ok((!result.members.is_empty()).then_some(result))
    }
}
