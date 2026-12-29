//! Entity fields of the DAL index as the Administration sees them.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use swlsp_admin::{EntityField, TwigVueMember};
use swlsp_shopware_dal::{Definition, Field, Index, association_target, unique_entity_definition};

type Fields = HashMap<String, Arc<[EntityField]>>;

pub(crate) struct AdminEntities {
    dal: Arc<Index>,
    /// The fields of every entity at one revision of the index.
    cache: Mutex<Option<(u64, Arc<Fields>)>>,
}

impl AdminEntities {
    pub(crate) fn new(dal: Arc<Index>) -> Self {
        Self {
            dal,
            cache: Mutex::default(),
        }
    }

    fn all(&self) -> swlsp_store::Result<Arc<Fields>> {
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        // Read before the definitions, so that a later change is noticed.
        let revision = self.dal.revision();
        if let Some((cached, fields)) = cache.as_ref()
            && *cached == revision
        {
            return Ok(fields.clone());
        }
        let definitions = self.dal.extended_definitions()?;
        let mut fields = Fields::new();
        for definition in &definitions {
            if definition.name.is_empty() || fields.contains_key(&definition.name) {
                continue;
            }
            // Fields of the wrong definition are worse than none.
            let found = unique_entity_definition(&definitions, &definition.name)
                .map(|definition| entity_fields(&definitions, definition))
                .unwrap_or_default();
            fields.insert(definition.name.clone(), found);
        }
        let fields = Arc::new(fields);
        *cache = Some((revision, fields.clone()));
        Ok(fields)
    }
}

impl swlsp_admin::EntitySchema for AdminEntities {
    fn revision(&self) -> u64 {
        self.dal.revision()
    }

    fn fields(&self, entity: &str) -> swlsp_store::Result<Arc<[EntityField]>> {
        Ok(self.all()?.get(entity).cloned().unwrap_or_default())
    }
}

fn entity_fields(definitions: &[Definition], definition: &Definition) -> Arc<[EntityField]> {
    let translation = format!("{}_translation", definition.name);
    let translation = unique_entity_definition(definitions, &translation);
    definition
        .fields
        .iter()
        .filter(|field| !field.name.is_empty())
        .map(|field| {
            let translated = translation
                .filter(|_| field.type_ == "TranslatedField")
                .and_then(|translation| {
                    translation
                        .fields
                        .iter()
                        .find(|candidate| candidate.name == field.name)
                });
            EntityField {
                member: TwigVueMember {
                    name: field.name.clone(),
                    type_: field_type(definitions, translated.unwrap_or(field)),
                    definition_path: definition.field_file(field).to_owned(),
                    definition_line: field.line,
                    ..TwigVueMember::default()
                },
                extension: !field.source_file.is_empty(),
                translated: field.type_ == "TranslatedField",
            }
        })
        .collect()
}

/// The TypeScript type of a field in an Admin API response; empty when the
/// field class does not tell.
fn field_type(definitions: &[Definition], field: &Field) -> String {
    if field.association {
        let Some(target) = association_target(definitions, field) else {
            return String::new();
        };
        let entity = if field.is_to_many() {
            "EntityCollection"
        } else {
            "Entity"
        };
        return format!("{entity}<'{}'>", target.name);
    }
    match field.type_.as_str() {
        "IdField"
        | "FkField"
        | "ParentFkField"
        | "NonUuidFkField"
        | "VersionField"
        | "ReferenceVersionField"
        | "StateMachineStateField"
        | "CreatedByField"
        | "UpdatedByField"
        | "StringField"
        | "LongTextField"
        | "EmailField"
        | "PasswordField"
        | "NumberRangeField"
        | "TreePathField"
        | "TimeZoneField"
        | "RemoteAddressField"
        | "DateField"
        | "DateTimeField"
        | "CreatedAtField"
        | "UpdatedAtField" => "string",
        "IntField" | "FloatField" | "AutoIncrementField" | "ChildCountField" | "TreeLevelField" => {
            "number"
        }
        "BoolField" | "LockedField" | "WasModifiedByUserField" => "boolean",
        "ManyToManyIdField" | "BreadcrumbField" => "string[]",
        "ListField" => "unknown[]",
        "PriceField" => {
            "Array<{ currencyId: string, net: number, gross: number, linked: boolean }>"
        }
        "CustomFields" => "Record<string, unknown>",
        _ => "",
    }
    .to_owned()
}
