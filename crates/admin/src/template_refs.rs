//! What `$refs` of a component leads to.

use std::sync::Arc;

use crate::*;

/// The refs of one name and the component behind each of them.
#[derive(Clone, Debug, Default)]
pub struct ResolvedTemplateRef {
    /// The component whose template declares the ref.
    pub owner: String,
    pub reference: VueTemplateRef,
    /// The referenced component; `None` for a native element.
    pub component: Option<Arc<VueComponent>>,
}

impl ResolvedTemplateRef {
    /// The instance members reachable through `$refs.name`. None for the
    /// array a `v-for` creates.
    pub fn members(&self) -> Vec<VueComponentMember> {
        match &self.component {
            Some(component) if !self.reference.repeated => component.template_members(),
            _ => Vec::new(),
        }
    }
}

impl AdminComponentIndexer {
    /// Every declaration of the ref `name` in the template of `owner`.
    pub fn resolve_template_ref(
        &self,
        owner: &VueComponent,
        name: &str,
    ) -> IndexResult<Vec<ResolvedTemplateRef>> {
        let mut result = Vec::new();
        for reference in &owner.template_refs {
            if reference.name != name {
                continue;
            }
            let component = if is_component_tag(&reference.tag) {
                // The instance has no access to what a wrapper passes on.
                match owner
                    .local_component(&reference.tag)
                    .or_else(|| owner.local_component(&camel_to_kebab(&reference.tag)))
                {
                    Some(local) => Some(Arc::new(self.resolve_local_component(local)?)),
                    None => self.own_tag_component(&reference.tag)?,
                }
            } else {
                None
            };
            result.push(ResolvedTemplateRef {
                owner: owner.name.clone(),
                reference: reference.clone(),
                component,
            });
        }
        Ok(result)
    }
}
