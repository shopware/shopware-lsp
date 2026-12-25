use std::collections::BTreeMap;

use swlsp_indexer::{Indexer, ParsedFile};

use crate::{Index, association_target, entity_definition};

const PARENT: &str = "/project/src/SetDefinition.php";
const CHILD: &str = "/project/src/SetTranslationDefinition.php";

fn parent(name: &str) -> String {
    format!(
        "<?php namespace Acme;
class SetDefinition extends EntityDefinition {{
    public const PREFIX = 'acme';
    const ENTITY_NAME = '{name}';
    protected function defineFields(): FieldCollection {{ return new FieldCollection([
        new IdField('id', 'id'),
        new TranslationsAssociationField(SetTranslationDefinition::class, 'set_id'),
    ]); }}
}}"
    )
}

fn child(members: &str) -> String {
    format!(
        "<?php namespace Acme;
class SetTranslationDefinition extends EntityTranslationDefinition {{
    {members}
    public function getParentDefinitionClass(): string {{ return SetDefinition::class; }}
    protected function defineFields(): FieldCollection {{ return new FieldCollection([
        new StringField('name', 'name'),
    ]); }}
}}"
    )
}

const CONSTANT: &str =
    "final public const ENTITY_NAME = SetDefinition::ENTITY_NAME . '_translation';
    public function getEntityName(): string { return self::ENTITY_NAME; }";

fn index(idx: &Index, path: &str, source: &str) {
    idx.index(&ParsedFile::from_source(path, source)).unwrap();
}

fn names(idx: &Index) -> Vec<String> {
    let mut names: Vec<_> = idx
        .definitions()
        .unwrap()
        .into_iter()
        .map(|definition| definition.name)
        .collect();
    names.sort();
    names
}

#[test]
fn a_composed_name_follows_the_other_definition() {
    let directory = tempfile::tempdir().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    // Unknown until the other file is indexed.
    index(&idx, CHILD, &child(CONSTANT));
    assert!(names(&idx).is_empty());
    assert!(idx.definitions_in_file(CHILD).unwrap().is_empty());
    index(&idx, PARENT, &parent("feature_set"));
    assert_eq!(names(&idx), ["feature_set", "feature_set_translation"]);
    let found = idx.definition("feature_set_translation").unwrap();
    assert_eq!(found[0].class, "SetTranslationDefinition");
    assert_eq!(found, idx.definitions_in_file(CHILD).unwrap());
    assert!(idx.definition("other_translation").unwrap().is_empty());

    let definitions = idx.extended_definitions().unwrap();
    let set = entity_definition(&definitions, "feature_set").unwrap();
    let translations = set.fields.iter().find(|field| field.association).unwrap();
    let target = association_target(&definitions, translations).unwrap();
    assert_eq!(target.name, "feature_set_translation");
    assert!(target.fields.iter().any(|f| f.name == "featureSetId"));

    // An unsaved rename of the other definition.
    let source = parent("renamed");
    let file = ParsedFile::from_source(PARENT, source.as_str());
    let live = idx
        .live_definitions(
            PARENT,
            &file.syntax_tree().unwrap().root(),
            file.line_index(),
        )
        .unwrap()
        .unwrap();
    let live = idx
        .extended_definitions_with(&BTreeMap::from([(PARENT, live.as_slice())]))
        .unwrap();
    assert!(entity_definition(&live, "renamed_translation").is_some());

    // The other file changes and disappears, across a restart.
    index(&idx, PARENT, &source);
    idx.close().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    assert_eq!(names(&idx), ["renamed", "renamed_translation"]);
    idx.removed_files(&[PARENT.to_owned()]).unwrap();
    assert!(names(&idx).is_empty());
    assert!(idx.definition("renamed_translation").unwrap().is_empty());
    idx.close().unwrap();
}

#[test]
fn reads_the_expressions_that_have_a_static_value() {
    for (members, expected) in [
        (CONSTANT, Some("feature_set_translation")),
        (
            "public function getEntityName(): string { return SetDefinition::ENTITY_NAME . '_translation'; }",
            Some("feature_set_translation"),
        ),
        (
            "const ENTITY_NAME = 'x_' . SetDefinition::PREFIX . '_a' . '_b';",
            Some("x_acme_a_b"),
        ),
        (
            "const PREFIX = 'own'; const ENTITY_NAME = self::PREFIX . '_text';",
            Some("own_text"),
        ),
        ("const ENTITY_NAME = 'plain' . '_text';", Some("plain_text")),
        ("const ENTITY_NAME = self::ENTITY_NAME . '_text';", None),
        (
            "const ENTITY_NAME = SetDefinition::MISSING . '_text';",
            None,
        ),
        (
            "public function getEntityName(): string { return strtolower('A') . '_text'; }",
            None,
        ),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let idx = Index::new(directory.path(), None).unwrap();
        index(&idx, PARENT, &parent("feature_set"));
        index(&idx, CHILD, &child(members));
        let found: Vec<_> = names(&idx)
            .into_iter()
            .filter(|name| name != "feature_set")
            .collect();
        assert_eq!(found, expected.as_slice(), "{members}");
        idx.close().unwrap();
    }
}

#[test]
fn definitions_that_name_each_other_have_no_name() {
    let directory = tempfile::tempdir().unwrap();
    let idx = Index::new(directory.path(), None).unwrap();
    for (class, other) in [("A", "B"), ("B", "A")] {
        let source = format!(
            "<?php class {class} extends EntityDefinition {{
    const ENTITY_NAME = {other}::ENTITY_NAME . '_x';
    protected function defineFields(): FieldCollection {{ return new FieldCollection([]); }}
}}"
        );
        index(&idx, &format!("/project/src/{class}.php"), &source);
    }
    assert!(names(&idx).is_empty());
    assert!(idx.definition("a_x").unwrap().is_empty());
    idx.close().unwrap();
}
