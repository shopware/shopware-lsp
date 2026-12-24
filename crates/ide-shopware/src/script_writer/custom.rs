//! Adapt only the owning app's XML declarations. Never add these definitions
//! to the shared PHP snapshot, where other apps could see them.
use swlsp_extension::{CustomEntity, DeclaredName};
use swlsp_shopware_dal::{CreateRequirement, Definition, Field};
use swlsp_textutil::case::snake_to_camel;

pub(super) fn definition(file: &str, entity: &CustomEntity) -> Definition {
    let mut fields = vec![Field {
        primary: true,
        ..field("id".into(), "IdField", &entity.name)
    }];
    for declaration in &entity.fields {
        // DynamicFieldFactory converts storage names and supplies the
        // foreign key alongside each owning to-one association.
        let name = &declaration.name;
        let mut property = snake_to_camel(&name.value.replace('-', "_"));
        if let Some(first) = property.get_mut(..1) {
            first.make_ascii_lowercase();
        }
        if property.is_empty() {
            continue;
        }
        let create = if declaration.required_on_create {
            CreateRequirement::Required
        } else {
            CreateRequirement::Optional
        };
        if declaration.translatable {
            fields.push(Field {
                create,
                ..field(property, "TranslatedField", name)
            });
            if !fields.iter().any(|f| f.name == "translations") {
                fields.push(Field {
                    association: true,
                    ..field("translations".into(), "TranslationsAssociationField", name)
                });
            }
            continue;
        }
        let kind = declaration.kind.as_str();
        let association = match kind {
            "many-to-one" => Some("ManyToOneAssociationField"),
            "one-to-one" => Some("OneToOneAssociationField"),
            "one-to-many" => Some("OneToManyAssociationField"),
            "many-to-many" => Some("ManyToManyAssociationField"),
            _ => None,
        };
        let mut storage_name = String::new();
        if matches!(kind, "many-to-one" | "one-to-one") {
            storage_name = format!("{}_id", name.value);
            fields.push(Field {
                create,
                storage_name: storage_name.clone(),
                ..field(format!("{property}Id"), "FkField", name)
            });
        }
        fields.push(Field {
            create: if association.is_some() {
                CreateRequirement::Optional
            } else {
                create
            },
            storage_name,
            association: association.is_some(),
            target_entity: declaration.reference.clone().unwrap_or_default(),
            ..field(property, association.unwrap_or(kind), name)
        });
    }
    for timestamp in swlsp_shopware_dal::timestamp_fields(entity.name.range(), entity.name.line) {
        if !fields.iter().any(|field| field.name == timestamp.name) {
            fields.push(timestamp);
        }
    }
    Definition {
        kind: "entity".into(),
        class: "DynamicEntityDefinition".into(),
        name: entity.name.value.clone(),
        name_range: entity.name.range(),
        line: entity.name.line,
        fields,
        file: file.to_owned(),
        ..Default::default()
    }
}

fn field(name: String, kind: &str, declaration: &DeclaredName) -> Field {
    Field {
        name,
        type_: kind.to_owned(),
        line: declaration.line,
        range: declaration.range(),
        ..Default::default()
    }
}
