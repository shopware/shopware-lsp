//! Scoped-slot consumer resolution on AdminComponentIndexer.

use crate::*;

impl AdminComponentIndexer {
    /// Every component contract that may own a slot directive. The flag is
    /// true only for a closed static or inferred dynamic owner.
    pub fn resolve_twig_slot_consumer_components(
        &self,
        template_path: &str,
        slot_start_tag: &SyntaxNode,
        owner_component: Option<&VueComponent>,
    ) -> IndexResult<(Vec<VueComponent>, bool)> {
        let Some(owner) = twig_slot_owner_starting_tag(slot_start_tag) else {
            return Ok((Vec::new(), false));
        };
        if let Some(selector) = twig_dynamic_component_selector(&owner) {
            let (_, components, complete) = self.resolve_dynamic_component_contracts_for_owner(
                template_path,
                &selector,
                owner_component,
                Some(&owner),
            )?;
            return Ok((components, complete));
        }
        let Some(name) = static_component_name_for_tag(&owner) else {
            return Ok((Vec::new(), false));
        };
        match self.get_component_for_template_tag(template_path, &name, owner_component)? {
            Some(component) => Ok((vec![component], true)),
            None => Ok((Vec::new(), false)),
        }
    }
}
