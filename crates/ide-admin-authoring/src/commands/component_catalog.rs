//! `shopware/admin/components/list` and `shopware/admin/components/get`: the
//! registered Administration components and the effective public contract of
//! one of them, looked up by name instead of by source position.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use swlsp_admin::{
    AdminComponentIndexer, ComponentRegistrationKind, VueComponent, VueComponentMemberKind,
};
use swlsp_ide::analytics::request::{Field, decode, present};
use swlsp_ide::analytics::{Result, check, errorf, is_zero, optional_file_uri};
use swlsp_lsp::{CommandFunc, CommandProvider, Context};
use swlsp_textutil::lowercase;

pub const LIST_ADMIN_COMPONENTS_COMMAND: &str = "shopware/admin/components/list";
pub const GET_ADMIN_COMPONENT_COMMAND: &str = "shopware/admin/components/get";

#[derive(Clone)]
pub struct AdminComponentCatalogProvider {
    index: Arc<AdminComponentIndexer>,
}

/// The components matching a search. `total` counts all matches, also those
/// beyond the requested limit.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AdminComponentList {
    pub total: usize,
    pub components: Vec<AdminComponentSummary>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminComponentSummary {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub extends: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub deprecated: String,
    /// The component definition, or its registration when that is unknown.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub file_uri: String,
    pub props: usize,
    pub events: usize,
    pub slots: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub overrides: usize,
}

/// One component, or similar names when there is none of the requested name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AdminComponentLookup {
    pub component: Option<AdminComponentEntry>,
    pub similar: Vec<String>,
}

/// The effective contract: the extends chain, mixins and overrides applied.
/// An entry has a `fileUri` only when another file than the component's own
/// definition (or template, for slots and blocks) declares it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminComponentEntry {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub deprecated: String,
    /// The parents, closest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extends: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mixins: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub definition_uri: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub template_uri: String,
    /// Members may exist at runtime that the static analysis cannot list.
    pub open_runtime_members: bool,
    pub registrations: Vec<AdminComponentRegistration>,
    pub props: Vec<AdminComponentPropEntry>,
    pub events: Vec<AdminComponentItem>,
    pub models: Vec<AdminComponentModelEntry>,
    pub slots: Vec<AdminComponentSlotEntry>,
    pub blocks: Vec<AdminComponentItem>,
    pub methods: Vec<AdminComponentItem>,
    pub computed: Vec<AdminComponentItem>,
    pub data: Vec<AdminComponentItem>,
    pub inject: Vec<AdminComponentItem>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminComponentRegistration {
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub file_uri: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub line: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminComponentPropEntry {
    #[serde(flatten)]
    pub item: AdminComponentItem,
    pub required: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub default: String,
    /// Every accepted value, when the declaration lists them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub allowed_values: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AdminComponentModelEntry {
    pub directive: String,
    pub prop: String,
    pub event: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminComponentSlotEntry {
    #[serde(flatten)]
    pub item: AdminComponentItem,
    /// The names of the slot's scope.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scope: Vec<AdminComponentItem>,
}

/// What every declared part of a component has.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminComponentItem {
    pub name: String,
    #[serde(rename = "type", skip_serializing_if = "String::is_empty")]
    pub ty: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub deprecated: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub file_uri: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub line: u32,
}

impl AdminComponentItem {
    fn new(name: &str, ty: &str, path: &str, home: &str, line: u32) -> Self {
        Self {
            name: name.to_owned(),
            ty: ty.to_owned(),
            file_uri: if path == home {
                String::new()
            } else {
                optional_file_uri(path)
            },
            line,
            ..Self::default()
        }
    }
}

impl AdminComponentCatalogProvider {
    pub fn new(index: Arc<AdminComponentIndexer>) -> Self {
        Self { index }
    }

    /// The components whose name contains every word of `search`, best match
    /// first. A `limit` of zero returns all. `names_only` leaves out
    /// everything that needs the effective component.
    pub fn list(
        &self,
        ctx: &Context,
        search: &str,
        limit: usize,
        names_only: bool,
    ) -> Result<AdminComponentList> {
        let search = lowercase(search.trim());
        let terms: Vec<&str> = search.split_whitespace().collect();
        let mut names = self.index.get_runtime_component_names()?;
        names.retain(|name| {
            let name = lowercase(name);
            terms.iter().all(|term| name.contains(term))
        });
        // The names are sorted, and the stable sort keeps that per rank.
        if !search.is_empty() {
            names.sort_by_key(|name| {
                let name = lowercase(name);
                (name != search, !name.starts_with(&search))
            });
        }
        let total = names.len();
        if limit > 0 {
            names.truncate(limit);
        }
        let mut components = Vec::with_capacity(names.len());
        for name in names {
            check(ctx)?;
            components.push(if names_only {
                AdminComponentSummary {
                    name,
                    ..AdminComponentSummary::default()
                }
            } else {
                self.summary(name)?
            });
        }
        Ok(AdminComponentList { total, components })
    }

    fn summary(&self, name: String) -> Result<AdminComponentSummary> {
        let registrations = self.registrations(&name)?;
        let component = self.index.get_component_for_template_tag("", &name, None)?;
        // The file may be gone since the names were read.
        let (Some(component), Some(base)) = (component, registrations.first()) else {
            return Ok(AdminComponentSummary {
                name,
                ..AdminComponentSummary::default()
            });
        };
        let mut path = self.definition_path(base)?;
        if path.is_empty() {
            path.clone_from(&base.file_path);
        }
        Ok(AdminComponentSummary {
            extends: base.extends_component.clone(),
            deprecated: component.deprecated.clone(),
            file_uri: optional_file_uri(&path),
            props: component.props.len(),
            events: component.component_events().len(),
            slots: component.slots.len(),
            overrides: registrations
                .iter()
                .filter(|registration| is_override(registration))
                .count(),
            name,
        })
    }

    /// The contract a template sees of `name`, which must match exactly.
    pub fn get(&self, ctx: &Context, name: &str) -> Result<AdminComponentLookup> {
        check(ctx)?;
        let name = name.trim();
        if name.is_empty() {
            return Err(errorf!("component name is required"));
        }
        let registrations = self.registrations(name)?;
        let component = self.index.get_component_for_template_tag("", name, None)?;
        let (Some(component), Some(base)) = (component, registrations.first()) else {
            return Ok(AdminComponentLookup {
                component: None,
                similar: swlsp_suggestion::similar(
                    name,
                    &self.index.get_runtime_component_names()?,
                ),
            });
        };
        check(ctx)?;
        // Overrides replace the paths of the effective component, but the
        // component itself lives where it was registered first.
        let base = self
            .index
            .get_component_registration_with_definition(base)?;
        let definition = self.definition_path(&base)?;
        let template = if base.template_path.is_empty() {
            component.template_path.clone()
        } else {
            base.template_path.clone()
        };
        let mut entry = contract(&component, &definition, &template);
        entry.extends = self.parents(ctx, name, &base.extends_component)?;
        entry.registrations = registrations
            .iter()
            .map(|registration| AdminComponentRegistration {
                kind: if registration.kind.is_unset() {
                    ComponentRegistrationKind::Register
                } else {
                    registration.kind
                }
                .as_str()
                .to_owned(),
                file_uri: optional_file_uri(&registration.file_path),
                line: registration.line,
            })
            .collect();
        Ok(AdminComponentLookup {
            component: Some(entry),
            similar: Vec::new(),
        })
    }

    /// The registrations of `name` in the order they are applied: overrides
    /// last.
    fn registrations(&self, name: &str) -> Result<Vec<VueComponent>> {
        let mut registrations = self.index.get_runtime_component(name)?;
        registrations.sort_by(|left, right| {
            is_override(left)
                .cmp(&is_override(right))
                .then_with(|| left.file_path.cmp(&right.file_path))
                .then_with(|| left.line.cmp(&right.line))
        });
        Ok(registrations)
    }

    /// The file defining `component`. The registration only knows the
    /// import, which may lack the extension.
    fn definition_path(&self, component: &VueComponent) -> Result<String> {
        if component.definition_path.is_empty() {
            return Ok(String::new());
        }
        let definition = self
            .index
            .get_component_definition(&component.definition_path)?;
        Ok(definition
            .map(|definition| definition.file_path)
            .filter(|path| !path.is_empty())
            .unwrap_or_else(|| component.definition_path.clone()))
    }

    fn parents(&self, ctx: &Context, name: &str, parent: &str) -> Result<Vec<String>> {
        let mut seen = HashSet::from([name.to_owned()]);
        let mut parent = parent.to_owned();
        let mut result = Vec::new();
        while !parent.is_empty() && seen.insert(parent.clone()) {
            check(ctx)?;
            let next = self
                .registrations(&parent)?
                .first()
                .map(|registration| registration.extends_component.clone())
                .unwrap_or_default();
            result.push(std::mem::replace(&mut parent, next));
        }
        Ok(result)
    }

    fn list_command(&self, ctx: &Context, args: Option<&Value>) -> Result<Value> {
        let (mut search, mut limit, mut names_only) = (String::new(), 0, false);
        if let Some(value) = present(args) {
            let members = decode(
                value,
                &[
                    ("search", Field::String),
                    ("limit", Field::Int),
                    ("namesOnly", Field::OptionalBool),
                ],
            )
            .map_err(|error| errorf!("invalid component list request: {error}"))?;
            search = members.string("search");
            limit = usize::try_from(members.int("limit"))
                .map_err(|_| errorf!("invalid component list request: limit is negative"))?;
            names_only = members.optional_bool("namesOnly").unwrap_or(false);
        }
        Ok(serde_json::to_value(
            self.list(ctx, &search, limit, names_only)?,
        )?)
    }

    fn get_command(&self, ctx: &Context, args: Option<&Value>) -> Result<Value> {
        let value = present(args).ok_or_else(|| errorf!("component name is required"))?;
        let members = decode(value, &[("name", Field::String)])
            .map_err(|error| errorf!("invalid component request: {error}"))?;
        Ok(serde_json::to_value(
            self.get(ctx, &members.string("name"))?,
        )?)
    }
}

impl CommandProvider for AdminComponentCatalogProvider {
    fn commands(&self, _ctx: &Context) -> BTreeMap<String, CommandFunc> {
        let (list, get) = (self.clone(), self.clone());
        let list: CommandFunc = Arc::new(move |ctx, args| list.list_command(ctx, args));
        let get: CommandFunc = Arc::new(move |ctx, args| get.get_command(ctx, args));
        BTreeMap::from([
            (LIST_ADMIN_COMPONENTS_COMMAND.to_owned(), list),
            (GET_ADMIN_COMPONENT_COMMAND.to_owned(), get),
        ])
    }
}

fn is_override(component: &VueComponent) -> bool {
    component.kind == ComponentRegistrationKind::Override
}

/// The parts of the entry the component alone provides.
fn contract(component: &VueComponent, definition: &str, template: &str) -> AdminComponentEntry {
    let props = component.props.iter().map(|prop| AdminComponentPropEntry {
        item: AdminComponentItem {
            description: prop.documentation.clone(),
            deprecated: prop.deprecated.clone(),
            ..AdminComponentItem::new(
                &prop.name,
                &prop.type_,
                &prop.file_path,
                definition,
                prop.line,
            )
        },
        required: prop.required,
        default: prop.default.clone(),
        // An incomplete list only holds the literal the default shows.
        allowed_values: if prop.allowed_values_complete {
            prop.allowed_values.clone()
        } else {
            Vec::new()
        },
    });
    let events = component.component_events();
    let events = events.iter().map(|event| AdminComponentItem {
        description: event.documentation.clone(),
        ..AdminComponentItem::new(
            &event.name,
            &event.type_,
            &event.file_path,
            definition,
            event.line,
        )
    });
    let models = component.component_models();
    let models = models.into_iter().map(|model| AdminComponentModelEntry {
        directive: model.attribute_name,
        prop: model.prop_name,
        event: model.event_name,
    });
    let slots = component.slots.iter().map(|slot| AdminComponentSlotEntry {
        item: AdminComponentItem::new(
            &slot.display_name(),
            &slot.payload_type,
            &slot.file_path,
            template,
            slot.line,
        ),
        scope: slot
            .members
            .iter()
            .map(|member| AdminComponentItem {
                name: member.name.clone(),
                ty: member.type_.clone(),
                ..AdminComponentItem::default()
            })
            .collect(),
    });
    let blocks = component.blocks.iter().map(|block| AdminComponentItem {
        deprecated: block.deprecated.clone(),
        ..AdminComponentItem::new(&block.name, "", &block.file_path, template, block.line)
    });
    let members = component.template_members();
    let members = |kind: VueComponentMemberKind| -> Vec<AdminComponentItem> {
        members
            .iter()
            .filter(|member| member.kind == kind)
            .map(|member| AdminComponentItem {
                deprecated: member.deprecated.clone(),
                ..AdminComponentItem::new(
                    &member.name,
                    &member.type_,
                    &member.file_path,
                    definition,
                    member.line,
                )
            })
            .collect()
    };
    AdminComponentEntry {
        name: component.name.clone(),
        deprecated: component.deprecated.clone(),
        mixins: component.mixins.clone(),
        definition_uri: optional_file_uri(definition),
        template_uri: optional_file_uri(template),
        open_runtime_members: component.open_runtime_members,
        props: props.collect(),
        events: events.collect(),
        models: models.collect(),
        slots: slots.collect(),
        blocks: blocks.collect(),
        methods: members(VueComponentMemberKind::Method),
        computed: members(VueComponentMemberKind::Computed),
        data: members(VueComponentMemberKind::Data),
        inject: members(VueComponentMemberKind::Inject),
        ..AdminComponentEntry::default()
    }
}
