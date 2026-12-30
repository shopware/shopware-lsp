//! The type of a prop declared only as `Object` or `Array`, read from what
//! parent templates pass: `<sw-order-user-card :order="order">`.

use crate::*;

/// How many parents up the type of a passed value may come from. A page
/// hands its entity to a tab, the tab to a card, the card to a form.
pub(crate) const PASSED_PROP_LEVELS: usize = 3;

pub(crate) struct PassedPropType {
    pub prop: String,
    pub type_: String,
    pub context_path: String,
}

impl AdminComponentIndexer {
    /// The types parent templates pass to the open props of `component`.
    /// A prop without agreement among them is left out.
    pub(crate) fn passed_prop_types(
        &self,
        component: &VueComponent,
        level: usize,
    ) -> IndexResult<Vec<PassedPropType>> {
        let open: Vec<&str> = component
            .props
            .iter()
            .filter(|prop| is_open_prop_type(&prop.type_))
            .map(|prop| prop.name.as_str())
            .collect();
        if open.is_empty() {
            return Ok(Vec::new());
        }
        let mut votes: BTreeMap<&str, PropVotes> = BTreeMap::new();
        let sources = self.passed_props.get_values_with_paths(&component.name)?;
        for (template_path, passed) in &sources {
            let mut passed: Vec<(&str, &VuePassedProp)> = passed
                .props
                .iter()
                .filter_map(|prop| {
                    let name = open.iter().find(|name| **name == prop.name)?;
                    Some((*name, prop))
                })
                .collect();
            if passed.is_empty() {
                continue;
            }
            let owner = self.template_owner(template_path)?;
            // A recursive component passes on what it got.
            if owner == component.name {
                continue;
            }
            let owner = self.effective_component_at(&owner, &mut HashSet::new(), level - 1)?;
            for (name, prop) in passed.drain(..) {
                let votes = votes.entry(name).or_default();
                votes.total += 1;
                if let Some(owner) = &owner
                    && let Some(type_) = self.passed_type(owner, template_path, prop)?
                {
                    votes.known.push(type_);
                }
            }
        }
        Ok(votes
            .into_iter()
            .filter_map(|(prop, votes)| votes.result(prop))
            .collect())
    }

    /// The component `template_path` belongs to, empty when unknown.
    fn template_owner(&self, template_path: &str) -> IndexResult<String> {
        let path = normalize_definition_path(template_path);
        let name = self.cached_template_component(&path);
        if !name.is_empty() {
            return Ok(name);
        }
        self.ensure_template_component_catalog(&self.get_all_components_view()?)?;
        Ok(self.cached_template_component(&path))
    }

    /// `(type, context path)` of a passed value, when it tells more than the
    /// declaration of the prop.
    fn passed_type(
        &self,
        owner: &VueComponent,
        template_path: &str,
        prop: &VuePassedProp,
    ) -> IndexResult<Option<(String, String)>> {
        if prop.expression.is_empty() {
            return Ok(None);
        }
        let mut visible: Vec<TwigVueBinding> = Vec::with_capacity(prop.aliases.len());
        for alias in &prop.aliases {
            let mut binding = TwigVueBinding {
                name: alias.name.clone(),
                kind: TwigVueBindingKind::For,
                ordinal: alias.ordinal,
                iterable: alias.iterable.clone(),
                ..Default::default()
            };
            self.enrich_twig_vue_for_binding(&mut binding, template_path, &visible, Some(owner))?;
            visible.retain(|outer| outer.name != binding.name);
            visible.push(binding);
        }
        let (resolved, found) = self.resolve_twig_vue_iterable_expression_type(
            &prop.expression,
            &visible,
            Some(owner),
        )?;
        let type_ = without_vue_nullish_type(&resolved.type_);
        if !found || is_open_prop_type(&type_) || !is_object_type(&type_) {
            return Ok(None);
        }
        let shape = self.resolve_vue_type(&type_, &resolved.context_path, &[])?;
        Ok((!shape.members.is_empty()).then_some((type_, resolved.context_path)))
    }
}

/// What the parents pass to one prop.
#[derive(Default)]
struct PropVotes {
    /// All values, including those of unknown type.
    total: usize,
    known: Vec<(String, String)>,
}

impl PropVotes {
    /// The one type everybody passes. With more unknown than known values it
    /// would be a guess, and different types mean that the component is
    /// generic.
    fn result(self, prop: &str) -> Option<PassedPropType> {
        let (type_, context_path) = self.known.first()?;
        if self.known.len() * 2 < self.total || self.known.iter().any(|(known, _)| known != type_) {
            return None;
        }
        Some(PassedPropType {
            prop: prop.to_owned(),
            type_: type_.clone(),
            context_path: context_path.clone(),
        })
    }
}

/// `Object`, `Array`, `[Object, null]` and the like.
fn is_open_prop_type(type_: &str) -> bool {
    let type_ = type_.trim();
    match type_
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        Some(constructors) if !constructors.is_empty() => constructors
            .split(',')
            .all(|constructor| is_weak_type_entry(constructor.trim())),
        _ => is_weak_vue_flow_seed(type_),
    }
}

/// Strings and numbers have members too, but are no `Object`.
fn is_object_type(type_: &str) -> bool {
    split_admin_type_top_level(type_, b'|')
        .iter()
        .map(|branch| branch.trim())
        .all(|branch| {
            !matches!(branch, "string" | "number" | "boolean")
                && !branch.starts_with(['\'', '"', '`'])
                && !branch.contains("=>")
        })
}
