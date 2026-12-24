//! EntityTranslationDefinition::getBaseFields and ReferenceVersionField
//! derive foreign keys and associations from another entity definition.
//! Resolve them after live overlays so changing the target updates them too.
use crate::index::{Definition, Field, append_missing};
use swlsp_textutil::case::snake_to_camel;
use swlsp_textutil::eq_ignore_case;

pub(crate) fn apply_base_fields(definitions: &mut [Definition]) {
    for index in 0..definitions.len() {
        let mut derived = Vec::new();
        let current = &definitions[index];
        if !current.translation_parent.is_empty()
            && let Some(parent) = unique_class_definition(definitions, &current.translation_parent)
        {
            derived.extend(base_fields(current, parent));
        }
        for reference in &current.reference_versions {
            let Some(target) = unique_class_definition(definitions, &reference.target_class) else {
                continue;
            };
            let property = snake_to_camel(&target.name);
            derived.push(Field {
                name: format!("{property}VersionId"),
                storage_name: format!("{}_version_id", target.name),
                type_: "ReferenceVersionField".to_owned(),
                stored: true,
                primary: reference.primary,
                range: reference.range,
                line: reference.line,
                ..Field::default()
            });
        }
        if !derived.is_empty() {
            append_missing(&mut definitions[index].fields, derived);
        }
    }
}

/// The unique non-translation definition for a parent or version reference.
pub fn unique_class_definition<'a>(
    definitions: &'a [Definition],
    class: &str,
) -> Option<&'a Definition> {
    let class = class.trim_start_matches('\\');
    if class.is_empty() {
        return None;
    }
    let mut matches = definitions.iter().filter(|d| {
        d.kind != "translation"
            && eq_ignore_case(d.fully_qualified_class.trim_start_matches('\\'), class)
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn base_fields(translation: &Definition, parent: &Definition) -> Vec<Field> {
    let property = snake_to_camel(&parent.name);
    let storage = format!("{}_id", parent.name);
    let key = |name: String, storage_name: String, type_: &str| Field {
        name,
        storage_name,
        type_: type_.to_owned(),
        stored: true,
        primary: true,
        range: translation.name_range,
        line: translation.line,
        ..Field::default()
    };
    let association = |name: String, storage_name: String, target_entity: String| Field {
        name,
        storage_name,
        type_: "ManyToOneAssociationField".to_owned(),
        association: true,
        target_entity,
        range: translation.name_range,
        line: translation.line,
        ..Field::default()
    };
    let mut fields = vec![
        key(format!("{property}Id"), storage.clone(), "FkField"),
        key("languageId".into(), "language_id".into(), "FkField"),
        association(property.clone(), storage, parent.name.clone()),
        association("language".into(), "language_id".into(), "language".into()),
    ];
    if parent.version_aware {
        fields.push(key(
            format!("{property}VersionId"),
            format!("{}_version_id", parent.name),
            "ReferenceVersionField",
        ));
    }
    fields
}

#[test]
fn translation_keys_follow_the_parent_definition() {
    use crate::{Index, association_target, entity_definition};
    use swlsp_indexer::{Indexer, ParsedFile};

    let cache = tempfile::tempdir().unwrap();
    let index = Index::new(cache.path(), None).unwrap();
    let file = "/src/Parent.php";
    let parent = r"<?php namespace App;
class LabelDefinition extends EntityDefinition {
    const ENTITY_NAME = 'custom_label';
    public function defineFields() { return new FieldCollection([new VersionField()]); }
}";
    let child = r"<?php namespace Translation;
use App\LabelDefinition as ParentDefinition;
class TextDefinition extends EntityTranslationDefinition {
    const ENTITY_NAME = 'custom_text';
    public function getParentDefinitionClass() { return ParentDefinition::class; }
    public function defineFields() { return new FieldCollection([new StringField('name', 'name')]); }
}";
    index
        .index(&ParsedFile::from_source("/src/Text.php", child))
        .unwrap();
    index.index(&ParsedFile::from_source(file, parent)).unwrap();
    let definitions = index.extended_definitions().unwrap();
    let text = entity_definition(&definitions, "custom_text").unwrap();
    for key in ["languageId", "customLabelId", "customLabelVersionId"] {
        assert!(
            text.fields
                .iter()
                .any(|field| field.name == key && field.primary),
            "{key}"
        );
    }
    let link = text
        .fields
        .iter()
        .find(|field| field.name == "customLabel")
        .unwrap();
    assert_eq!(
        association_target(&definitions, link).unwrap().name,
        "custom_label"
    );
    let changed = parent.replace("new VersionField()", "");
    index
        .index(&ParsedFile::from_source(file, changed))
        .unwrap();
    assert!(
        index
            .field_definitions("customLabelVersionId", false)
            .unwrap()
            .is_empty()
    );
    index.removed_files(&[file.to_owned()]).unwrap();
    assert!(
        index
            .field_definitions("customLabelId", false)
            .unwrap()
            .is_empty()
    );
    index.close().unwrap();
}
