//! The contract a wrapper component takes over from the components it passes
//! `$attrs` on to.

use std::sync::Arc;

use crate::indexer::is_meteor_declaration_path;
use crate::indexer_components::{read_lock, write_lock};
use crate::*;

impl AdminComponentIndexer {
    /// The contract of the global component `name` as a template tag sees it:
    /// the effective component plus what it passes on to wrapped components.
    /// The component's own code never sees the latter, so `this` must not be
    /// resolved against the result.
    pub(crate) fn tag_component(&self, name: &str) -> IndexResult<Option<Arc<VueComponent>>> {
        self.follow_entity_schema();
        let epoch = {
            let cache = read_lock(&self.effective_cache);
            if let Some(cached) = cache.tags.get(name) {
                return Ok(Some(cached.clone()));
            }
            cache.epoch
        };
        let Some(component) = self.own_tag_component(name)? else {
            return Ok(None);
        };
        let component = self.with_wrapped_contracts(component)?;
        let mut cache = write_lock(&self.effective_cache);
        if cache.epoch == epoch {
            cache.tags.insert(name.to_owned(), component.clone());
        }
        Ok(Some(component))
    }

    pub(crate) fn own_tag_component(&self, name: &str) -> IndexResult<Option<Arc<VueComponent>>> {
        match self.effective_component(name, &mut HashSet::new())? {
            Some(component) => self
                .shared_component_with_live_vue_document(component)
                .map(Some),
            None => Ok(None),
        }
    }

    pub(crate) fn with_wrapped_contracts(
        &self,
        component: Arc<VueComponent>,
    ) -> IndexResult<Arc<VueComponent>> {
        self.wrapped_contracts(component, &mut HashSet::new())
    }

    fn wrapped_contracts(
        &self,
        component: Arc<VueComponent>,
        resolving: &mut HashSet<(String, String)>,
    ) -> IndexResult<Arc<VueComponent>> {
        if component.attrs_targets.is_empty() {
            return Ok(component);
        }
        let key = (component.name.clone(), component.definition_path.clone());
        if !resolving.insert(key.clone()) {
            return Ok(component);
        }
        let mut wrapped = VueComponent::default();
        for target in &component.attrs_targets {
            let resolved = match component.local_component(&target.component) {
                Some(local) => Some(Arc::new(self.resolve_local_component(local)?)),
                None => self.own_tag_component(&target.component)?,
            };
            if let Some(resolved) = resolved {
                let resolved = self.wrapped_contracts(resolved, resolving)?;
                add_wrapped_contract(&mut wrapped, target, &resolved);
            }
        }
        resolving.remove(&key);
        // A target that sets the prop itself ignores what the caller passes,
        // so no value is wrong while that target is rendered.
        for prop in &mut wrapped.props {
            if component
                .attrs_targets
                .iter()
                .any(|target| target.fixed_props.contains(&prop.name))
            {
                prop.allowed_values_complete = false;
            }
        }

        let mut result = Arc::unwrap_or_clone(component);
        for prop in wrapped.props {
            if result.component_prop(&prop.name).is_none() {
                result.props.push(prop);
            }
        }
        for event in wrapped.events {
            if result.component_event(&event.name).is_none() {
                result.events.push(event);
            }
        }
        let own_slots: HashSet<String> = result
            .slots
            .iter()
            .map(VueComponentSlot::identity_key)
            .collect();
        result.slots.extend(
            wrapped
                .slots
                .into_iter()
                .filter(|slot| !own_slots.contains(&slot.identity_key())),
        );
        Ok(Arc::new(result))
    }

    /// The declaration of a Meteor component, not the Shopware component
    /// that wraps it under the same name.
    pub(crate) fn meteor_component(&self, name: &str) -> IndexResult<Option<VueComponent>> {
        Ok(self
            .get_component(name)?
            .into_iter()
            .find(|component| is_meteor_declaration_path(&component.file_path)))
    }
}

/// Adds what `target` accepts from its wrapper. Of several targets only one
/// is rendered, so a prop accepts what any of them does.
fn add_wrapped_contract(
    wrapped: &mut VueComponent,
    target: &VueAttrsTarget,
    component: &VueComponent,
) {
    let source = |file_path: &str| {
        [
            file_path,
            component.definition_path.as_str(),
            component.file_path.as_str(),
        ]
        .into_iter()
        .find(|path| !path.is_empty())
        .unwrap_or_default()
        .to_owned()
    };
    for prop in &component.props {
        if target.fixed_props.contains(&prop.name) {
            continue;
        }
        let Some(existing) = wrapped
            .props
            .iter_mut()
            .find(|existing| existing.name == prop.name)
        else {
            wrapped.props.push(VueComponentProp {
                // The wrapper may set it before `$attrs`.
                required: false,
                file_path: source(&prop.file_path),
                ..prop.clone()
            });
            continue;
        };
        existing.type_ = if existing.type_.is_empty() || prop.type_.is_empty() {
            String::new()
        } else {
            merge_prop_types(&existing.type_, &prop.type_)
        };
        existing.allowed_values_complete &= prop.allowed_values_complete;
        for value in &prop.allowed_values {
            if !existing.allowed_values.contains(value) {
                existing.allowed_values.push(value.clone());
            }
        }
        if existing.default != prop.default {
            existing.default.clear();
        }
        if prop.deprecated.is_empty() {
            existing.deprecated.clear();
        }
    }
    for mut event in component.component_events() {
        if wrapped.component_event(&event.name).is_none() {
            event.file_path = source(&event.file_path);
            wrapped.events.push(event);
        }
    }
    if !target.slots {
        return;
    }
    for slot in &component.slots {
        let key = slot.identity_key();
        if !wrapped
            .slots
            .iter()
            .any(|known| known.identity_key() == key)
        {
            wrapped.slots.push(slot.clone());
        }
    }
}

/// Joins two prop types. `Boolean` of an Options API prop and `boolean` of a
/// declaration are the same type.
fn merge_prop_types(left: &str, right: &str) -> String {
    let mut seen = HashSet::new();
    let branches = prop_type_branches(left)
        .into_iter()
        .chain(prop_type_branches(right))
        .filter(|branch| seen.insert(branch.to_lowercase()))
        .collect::<Vec<_>>();
    branches.join(" | ")
}

/// The alternatives of `string | number` or `[String, Number]`.
fn prop_type_branches(type_: &str) -> Vec<String> {
    let type_ = type_.trim();
    if let Some(constructors) = type_
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .map(|list| list.split(',').map(str::trim).collect::<Vec<_>>())
        && constructors.iter().all(|name| {
            name.starts_with(|first: char| first.is_ascii_uppercase())
                && name.chars().all(char::is_alphanumeric)
        })
    {
        return constructors.into_iter().map(str::to_owned).collect();
    }
    split_admin_type_top_level(type_, b'|')
        .into_iter()
        .map(|branch| branch.trim().to_owned())
        .filter(|branch| !branch.is_empty())
        .collect()
}
