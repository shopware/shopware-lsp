//! The type of a prop declared only as `Object` or `Array`, read from what
//! parent templates pass: `<sw-order-user-card :order="order">`. The parent of
//! a routed component is the one with the `<router-view>`.

use std::sync::Arc;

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
        let mut collect =
            |owner: &str, template_path: &str, passed: &VuePassedProps| -> IndexResult<()> {
                let owner = self.effective_component_at(owner, &mut HashSet::new(), level - 1)?;
                for prop in &passed.props {
                    let Some(name) = open.iter().find(|name| **name == prop.name) else {
                        continue;
                    };
                    let votes = votes.entry(name).or_default();
                    votes.total += 1;
                    if let Some(owner) = &owner
                        && let Some(type_) = self.passed_type(owner, template_path, prop)?
                    {
                        votes.known.push(type_);
                    }
                }
                Ok(())
            };
        let passes_open = |passed: &VuePassedProps| {
            passed
                .props
                .iter()
                .any(|prop| open.contains(&prop.name.as_str()))
        };
        for (template_path, passed) in &self.passed_props.get_values_with_paths(&component.name)? {
            if !passes_open(passed) {
                continue;
            }
            let owner = self.template_owner(template_path)?;
            // A recursive component passes on what it got.
            if owner != component.name {
                collect(&owner, template_path, passed)?;
            }
        }
        let hosts = self.route_hosts()?;
        if let Some(hosts) = hosts.get(&camel_to_kebab(&component.name)) {
            for (template_path, passed) in &self.passed_props.get_values_with_paths(ROUTER_VIEW)? {
                if !passes_open(passed) {
                    continue;
                }
                let template_owner = self.template_owner(template_path)?;
                for host in hosts {
                    if self.component_is_or_extends(host, &template_owner)? {
                        collect(host, template_path, passed)?;
                    }
                }
            }
        }
        Ok(votes
            .into_iter()
            .filter_map(|(prop, votes)| votes.result(prop))
            .collect())
    }

    /// The components whose `<router-view>` renders a component, by the name
    /// of the rendered one: `sw.customer.detail` for `sw.customer.detail.base`.
    fn route_hosts(&self) -> IndexResult<Arc<HashMap<String, BTreeSet<String>>>> {
        let epoch = {
            let cache = read_lock(&self.effective_cache);
            if let Some(hosts) = &cache.route_hosts {
                return Ok(hosts.clone());
            }
            cache.epoch
        };
        let routes = self.get_all_module_routes()?;
        let mut by_name: HashMap<&str, Vec<&str>> = HashMap::new();
        for route in routes.iter().filter(|route| !route.component.is_empty()) {
            by_name
                .entry(route.name.as_str())
                .or_default()
                .push(&route.component);
        }
        let mut hosts: HashMap<String, BTreeSet<String>> = HashMap::new();
        for route in routes.iter().filter(|route| !route.component.is_empty()) {
            let parents = route
                .name
                .rsplit_once('.')
                .and_then(|(parent, _)| by_name.get(parent));
            for parent in parents.into_iter().flatten() {
                hosts
                    .entry(camel_to_kebab(&route.component))
                    .or_default()
                    .insert(camel_to_kebab(parent));
            }
        }
        let hosts = Arc::new(hosts);
        let mut cache = write_lock(&self.effective_cache);
        if cache.epoch == epoch {
            cache.route_hosts = Some(hosts.clone());
        }
        Ok(hosts)
    }

    /// Whether `name` renders the template of `ancestor`, its own or one it
    /// inherits: `sw-customer-create` extends `sw-customer-detail`.
    fn component_is_or_extends(&self, name: &str, ancestor: &str) -> IndexResult<bool> {
        let mut name = name.to_owned();
        let mut seen = HashSet::new();
        while !name.is_empty() && seen.insert(name.clone()) {
            if name == ancestor {
                return Ok(true);
            }
            name = self
                .effective_component_at(&name, &mut HashSet::new(), 0)?
                .map(|component| component.extends_component.clone())
                .unwrap_or_default();
        }
        Ok(false)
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
        if !found || is_open_prop_type(type_.trim_end_matches("[]")) || !is_object_type(&type_) {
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
