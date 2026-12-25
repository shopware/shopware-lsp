//! `shopware/dal/entities/list` and `shopware/dal/entities/get`: the indexed
//! DAL entities and the fields and associations of one of them at runtime,
//! looked up by technical name and association path.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use swlsp_ide::analytics::request::{Field as RequestField, decode, present};
use swlsp_ide::analytics::{Result, check, errorf, is_zero, optional_file_uri, relative_inside};
use swlsp_lsp::{CommandFunc, CommandProvider, Context};
use swlsp_shopware_dal::{
    CreateRequirement, Definition, Field, WriteChoice, association_target, entity_candidates,
    in_test_directory, unique_class_definition,
};
use swlsp_suggestion::{Case, unique_closest_by};
use swlsp_textutil::lowercase;

use crate::dal_criteria::choices::Checks;
use crate::dal_criteria::{Catalog, Snapshot};

pub const LIST_DAL_ENTITIES_COMMAND: &str = "shopware/dal/entities/list";
pub const GET_DAL_ENTITY_COMMAND: &str = "shopware/dal/entities/get";

#[derive(Clone)]
pub struct DalEntityCatalogProvider {
    root: String,
    catalog: Arc<Catalog>,
}

/// The entities matching a search. `total` counts all matches, also those
/// beyond the requested limit.
#[derive(Debug, Default, Serialize)]
struct EntityList {
    total: usize,
    entities: Vec<EntitySummary>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct EntitySummary {
    name: String,
    /// `entity`, `mapping` or `translation`.
    kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    file_uri: String,
    fields: usize,
    associations: usize,
}

/// The entity, or why there is none and similar names.
#[derive(Debug, Default, Serialize)]
struct EntityLookup {
    entity: Option<EntityEntry>,
    #[serde(skip_serializing_if = "String::is_empty")]
    error: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    similar: Vec<String>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct EntityEntry {
    name: String,
    kind: String,
    definition_class: String,
    /// Empty when the DAL hydrates the generic `ArrayEntity`.
    #[serde(skip_serializing_if = "String::is_empty")]
    entity_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    file_uri: String,
    #[serde(skip_serializing_if = "is_zero")]
    line: u32,
    /// Other definitions of the same name, which this one was chosen over.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    other_definitions: Vec<OtherDefinition>,
    version_aware: bool,
    inheritance_aware: bool,
    fields: Vec<FieldEntry>,
    associations: Vec<AssociationEntry>,
    /// Properties only the sales-channel repository of the entity has.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sales_channel_fields: Vec<String>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct OtherDefinition {
    definition_class: String,
    file_uri: String,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct FieldEntry {
    name: String,
    #[serde(rename = "type")]
    ty: String,
    /// The database column; a field without one is not stored on its own.
    #[serde(skip_serializing_if = "String::is_empty")]
    column: String,
    #[serde(skip_serializing_if = "is_zero")]
    primary: bool,
    /// `always`, `parentOnly` or `childOnly`.
    #[serde(skip_serializing_if = "str::is_empty")]
    required_on_create: &'static str,
    /// The entity a foreign key references.
    #[serde(skip_serializing_if = "String::is_empty")]
    references: String,
    #[serde(skip_serializing_if = "is_zero")]
    computed: bool,
    #[serde(skip_serializing_if = "is_zero")]
    runtime: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    allowed_values: Vec<Value>,
    #[serde(flatten)]
    source: Source,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct AssociationEntry {
    name: String,
    #[serde(rename = "type")]
    ty: String,
    /// The associated entity; empty when its definition is not indexed.
    #[serde(skip_serializing_if = "String::is_empty")]
    entity: String,
    to_many: bool,
    #[serde(flatten)]
    source: Source,
}

/// Where a part is declared. The file is only named when an entity extension
/// declares it instead of the definition.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    #[serde(skip_serializing_if = "String::is_empty")]
    extension_uri: String,
    #[serde(skip_serializing_if = "is_zero")]
    line: u32,
}

impl Source {
    fn new(field: &Field) -> Self {
        Self {
            extension_uri: optional_file_uri(&field.source_file),
            line: field.line,
        }
    }
}

impl DalEntityCatalogProvider {
    pub(crate) fn new(root: impl Into<String>, catalog: Arc<Catalog>) -> Self {
        Self {
            root: root.into(),
            catalog,
        }
    }

    fn snapshot(&self, ctx: &Context) -> Result<Arc<Snapshot>> {
        check(ctx)?;
        self.catalog
            .snapshot(ctx)
            .ok_or_else(|| errorf!("the DAL index is unavailable"))
    }

    /// Whether `file` belongs to the tests of the project, which itself may
    /// live below a `tests` directory.
    fn in_tests(&self, file: &str) -> bool {
        in_test_directory(relative_inside(&self.root, file).as_deref().unwrap_or(file))
    }

    /// The fields `definition` has outside of tests. Shopware's own tests
    /// extend shipped entities such as `product`.
    fn fields<'a>(&self, definition: &'a Definition) -> impl Iterator<Item = &'a Field> {
        let extended_by_tests = self.in_tests(&definition.file);
        definition.fields.iter().filter(move |field| {
            extended_by_tests || field.source_file.is_empty() || !self.in_tests(&field.source_file)
        })
    }

    /// The names of all entities a file outside of tests defines, sorted.
    fn names<'a>(&self, definitions: &'a [Definition]) -> BTreeSet<&'a str> {
        definitions
            .iter()
            .filter(|definition| !definition.name.is_empty() && !self.in_tests(&definition.file))
            .map(|definition| definition.name.as_str())
            .collect()
    }

    /// The entities whose name contains every word of `search`, best match
    /// first. A `limit` of zero returns all.
    fn list(&self, ctx: &Context, search: &str, limit: usize) -> Result<EntityList> {
        let snapshot = self.snapshot(ctx)?;
        let search = lowercase(search.trim());
        let mut matches: Vec<&Definition> = self
            .names(&snapshot.definitions)
            .into_iter()
            .filter(|name| {
                let name = lowercase(name);
                search.split_whitespace().all(|word| name.contains(word))
            })
            .filter_map(|name| candidates(&snapshot.definitions, name).into_iter().next())
            .collect();
        // The names are sorted, and the stable sort keeps that per rank.
        matches.sort_by_key(|definition| {
            (
                definition.name != search,
                definition.kind != "entity",
                !definition.name.starts_with(&search),
            )
        });
        let total = matches.len();
        if limit > 0 {
            matches.truncate(limit);
        }
        let entities = matches
            .into_iter()
            .map(|definition| {
                let associations = self
                    .fields(definition)
                    .filter(|field| field.association)
                    .count();
                EntitySummary {
                    name: definition.name.clone(),
                    kind: definition.kind.clone(),
                    file_uri: optional_file_uri(&definition.file),
                    fields: self.fields(definition).count() - associations,
                    associations,
                }
            })
            .collect();
        Ok(EntityList { total, entities })
    }

    /// The entity reached from `entity` by the dot-separated association
    /// `path`, which may repeat the entity name as DAL field paths do.
    fn get(&self, ctx: &Context, entity: &str, path: &str) -> Result<EntityLookup> {
        let snapshot = self.snapshot(ctx)?;
        let definitions = snapshot.definitions.as_slice();
        let entity = entity.trim();
        if entity.is_empty() {
            return Err(errorf!("entity name is required"));
        }
        let Some(mut current) = candidates(definitions, entity).into_iter().next() else {
            let names: Vec<&str> = self.names(definitions).into_iter().collect();
            return Ok(EntityLookup {
                error: format!("unknown DAL entity {entity:?}"),
                similar: similar(entity, &names),
                ..EntityLookup::default()
            });
        };
        let path = path.trim();
        let path = path
            .strip_prefix(entity)
            .and_then(|rest| rest.strip_prefix('.'))
            .filter(|_| !self.fields(current).any(|field| field.name == entity))
            .unwrap_or(path);
        for segment in path.split('.').filter(|_| !path.is_empty()) {
            check(ctx)?;
            match self.follow(definitions, current, segment) {
                Ok(target) => current = target,
                Err((error, similar)) => {
                    return Ok(EntityLookup {
                        entity: None,
                        error,
                        similar,
                    });
                }
            }
        }
        Ok(EntityLookup {
            entity: Some(self.describe(ctx, definitions, current)),
            ..EntityLookup::default()
        })
    }

    /// The entity behind the association `segment` of `current`, or why there
    /// is none and similar associations.
    fn follow<'a>(
        &self,
        definitions: &'a [Definition],
        current: &Definition,
        segment: &str,
    ) -> std::result::Result<&'a Definition, (String, Vec<String>)> {
        let owner = &current.name;
        let field = self.fields(current).find(|field| field.name == segment);
        let error = match field {
            Some(field) if field.association => {
                if let Some(target) = association_target(definitions, field) {
                    return Ok(target);
                }
                return Err((
                    format!(
                        "the target {:?} of the association {owner}.{segment} is not indexed",
                        if field.target_entity.is_empty() {
                            &field.target_class
                        } else {
                            &field.target_entity
                        }
                    ),
                    Vec::new(),
                ));
            }
            Some(field) => format!(
                "{owner}.{segment} is a field ({}), not an association",
                field.type_
            ),
            None => format!("the entity {owner} has no association {segment:?}"),
        };
        let associations: Vec<&str> = self
            .fields(current)
            .filter(|field| field.association)
            .map(|field| field.name.as_str())
            .collect();
        Err((error, similar(segment, &associations)))
    }

    fn describe(
        &self,
        ctx: &Context,
        definitions: &[Definition],
        definition: &Definition,
    ) -> EntityEntry {
        let mut checks = Checks::new(&self.catalog.options);
        let (associations, fields): (Vec<&Field>, Vec<&Field>) =
            self.fields(definition).partition(|field| field.association);
        let foreign_key_target = |field: &Field| {
            unique_class_definition(definitions, &field.target_class).or_else(|| {
                // The key of an association that names its target.
                let owner = associations.iter().find(|association| {
                    field.type_ == "FkField"
                        && !association.is_to_many()
                        && !field.storage_name.is_empty()
                        && association.storage_name == field.storage_name
                })?;
                association_target(definitions, owner)
            })
        };
        let mut sales_channel_fields = definition.sales_channel_fields.clone();
        sales_channel_fields.sort();
        sales_channel_fields.dedup();
        EntityEntry {
            name: definition.name.clone(),
            kind: definition.kind.clone(),
            definition_class: definition.fully_qualified_class.clone(),
            entity_class: if definition.entity_class_declared {
                definition.entity_class.clone()
            } else {
                String::new()
            },
            file_uri: optional_file_uri(&definition.file),
            line: definition.line,
            other_definitions: candidates(definitions, &definition.name)
                .into_iter()
                .filter(|other| !std::ptr::eq(*other, definition))
                .map(|other| OtherDefinition {
                    definition_class: other.fully_qualified_class.clone(),
                    file_uri: optional_file_uri(&other.file),
                })
                .collect(),
            version_aware: definition.version_aware,
            inheritance_aware: definition.inheritance_aware,
            fields: fields
                .into_iter()
                .map(|field| FieldEntry {
                    name: field.name.clone(),
                    ty: field.type_.clone(),
                    column: if field.stored {
                        field.storage_name.clone()
                    } else {
                        String::new()
                    },
                    primary: field.primary,
                    required_on_create: match field.create {
                        CreateRequirement::Optional => "",
                        CreateRequirement::Required => "always",
                        CreateRequirement::ParentOnly => "parentOnly",
                        CreateRequirement::ChildOnly => "childOnly",
                    },
                    references: foreign_key_target(field)
                        .map(|target| target.name.clone())
                        .unwrap_or_default(),
                    computed: field.computed,
                    runtime: field.runtime,
                    allowed_values: checks
                        .allowed(ctx, field)
                        .map(|options| options.values.iter().filter_map(choice).collect())
                        .unwrap_or_default(),
                    source: Source::new(field),
                })
                .collect(),
            associations: associations
                .into_iter()
                .map(|field| AssociationEntry {
                    name: field.name.clone(),
                    ty: field.type_.clone(),
                    entity: association_target(definitions, field)
                        .map(|target| target.name.clone())
                        .unwrap_or_default(),
                    to_many: field.is_to_many(),
                    source: Source::new(field),
                })
                .collect(),
            sales_channel_fields,
        }
    }

    fn list_command(&self, ctx: &Context, args: Option<&Value>) -> Result<Value> {
        let (mut search, mut limit) = (String::new(), 0);
        if let Some(value) = present(args) {
            let members = decode(
                value,
                &[
                    ("search", RequestField::String),
                    ("limit", RequestField::Int),
                ],
            )
            .map_err(|error| errorf!("invalid entity list request: {error}"))?;
            search = members.string("search");
            limit = usize::try_from(members.int("limit"))
                .map_err(|_| errorf!("invalid entity list request: limit is negative"))?;
        }
        Ok(serde_json::to_value(self.list(ctx, &search, limit)?)?)
    }

    fn get_command(&self, ctx: &Context, args: Option<&Value>) -> Result<Value> {
        let value = present(args).ok_or_else(|| errorf!("entity name is required"))?;
        let members = decode(
            value,
            &[
                ("entity", RequestField::String),
                ("path", RequestField::String),
            ],
        )
        .map_err(|error| errorf!("invalid entity request: {error}"))?;
        let lookup = self.get(ctx, &members.string("entity"), &members.string("path"))?;
        Ok(serde_json::to_value(lookup)?)
    }
}

impl CommandProvider for DalEntityCatalogProvider {
    fn commands(&self, _ctx: &Context) -> BTreeMap<String, CommandFunc> {
        let (list, get) = (self.clone(), self.clone());
        let list: CommandFunc = Arc::new(move |ctx, args| list.list_command(ctx, args));
        let get: CommandFunc = Arc::new(move |ctx, args| get.get_command(ctx, args));
        BTreeMap::from([
            (LIST_DAL_ENTITIES_COMMAND.to_owned(), list),
            (GET_DAL_ENTITY_COMMAND.to_owned(), get),
        ])
    }
}

/// The definitions of the entity `name` in a stable order.
fn candidates<'a>(definitions: &'a [Definition], name: &str) -> Vec<&'a Definition> {
    let mut found = entity_candidates(definitions, name);
    found.sort_by(|left, right| (&left.file, left.line).cmp(&(&right.file, right.line)));
    found
}

/// Similar names, a likely typo of one of them first.
fn similar(input: &str, names: &[&str]) -> Vec<String> {
    let closest = unique_closest_by(
        input,
        names.iter().copied(),
        Case::AsciiInsensitive,
        2,
        |name| name,
    );
    let mut result: Vec<String> = closest.map(str::to_owned).into_iter().collect();
    for name in swlsp_suggestion::similar(input, names) {
        if !result.contains(&name) {
            result.push(name);
        }
    }
    result.truncate(5);
    result
}

fn choice(choice: &WriteChoice) -> Option<Value> {
    match choice {
        WriteChoice::String(value) => Some(value.as_str().into()),
        WriteChoice::Integer(value) => Some((*value).into()),
        WriteChoice::Float(value) => value.parse::<f64>().ok().map(Value::from),
        WriteChoice::Constant { .. } => None,
    }
}
