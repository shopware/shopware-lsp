use super::*;

fn definition(name: &str, target: &str) -> Definition {
    Definition {
        name: name.into(),
        kind: "entity".into(),
        fields: vec![
            Field {
                name: "name".into(),
                ..Field::default()
            },
            Field {
                name: "cover".into(),
                association: true,
                target_entity: target.into(),
                ..Field::default()
            },
        ],
        ..Definition::default()
    }
}

#[test]
fn qualified_path_preserves_byte_ranges_and_empty_segments() {
    let definitions = [definition("product", "media"), definition("media", "media")];
    let path = FieldPath {
        value: "product.cover.ü.",
        start: 5.into(),
    };
    let segments = path
        .segments()
        .map(|s| {
            (
                s.name,
                u32::from(s.range.start()),
                u32::from(s.range.end()),
                s.has_suffix,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        segments,
        [
            ("product", 5, 12, true),
            ("cover", 13, 18, true),
            ("ü", 19, 21, true),
            ("", 22, 22, false)
        ]
    );
    assert_eq!(path.segment_at(12).unwrap().name, "product");
    assert_eq!(path.segment_at(13).unwrap().name, "cover");
    assert_eq!(path.segment_at(22).unwrap().name, "");
    let steps = path
        .walk(&definitions, &definitions[0], true)
        .collect::<Vec<_>>();
    assert_eq!(steps.len(), 3);
    assert!(steps[0].entity_prefix);
    assert_eq!(steps[1].field.unwrap().name, "cover");
    assert_eq!(steps[2].definition.name, "media");
    assert!(steps[2].field.is_none());
    assert_eq!(path.walk(&definitions, &definitions[0], false).count(), 1);
}

#[test]
fn relative_paths_never_treat_an_association_as_an_entity_prefix() {
    let definitions = [definition("cover", "media"), definition("media", "media")];
    let path = FieldPath {
        value: "cover.name",
        start: 0.into(),
    };
    let relative = path
        .unscoped_relative_at(&definitions, 7, || false)
        .step()
        .unwrap();
    assert_eq!(relative.definition.name, "media");
    let qualified = path.unscoped_at(&definitions, 7, || false).step().unwrap();
    assert_eq!(qualified.definition.name, "cover");
}

#[test]
fn unscoped_paths_require_an_unambiguous_association_target() {
    let mut definitions = [definition("product", "media"), definition("media", "media")];
    let path = FieldPath {
        value: "cover.name",
        start: 0.into(),
    };
    assert_eq!(
        path.unscoped_at(&definitions, 7, || false)
            .step()
            .unwrap()
            .definition
            .name,
        "media"
    );
    assert!(matches!(
        path.unscoped_at(&definitions, 7, || true),
        FieldResolution::Unresolved
    ));
    definitions[1].fields[1].target_entity = "product".into();
    assert!(matches!(
        path.unscoped_at(&definitions, 7, || false),
        FieldResolution::Unresolved
    ));
    // Another repository has a cover association, but its target has no name.
    definitions[0].fields.retain(|field| field.name != "name");
    assert_eq!(
        path.unscoped_at(&definitions, 7, || false)
            .step()
            .unwrap()
            .definition
            .name,
        "media"
    );
    let partial = FieldPath {
        value: "cover.na",
        start: 0.into(),
    };
    assert!(matches!(
        partial.unscoped_at(&definitions, 7, || false),
        FieldResolution::Unresolved
    ));
    let qualified = FieldPath {
        value: "product.cover.name",
        start: 0.into(),
    };
    assert_eq!(
        qualified
            .unscoped_at(&definitions, 16, || false)
            .step()
            .unwrap()
            .definition
            .name,
        "media"
    );
    let unknown = FieldPath {
        value: "missing.name",
        start: 0.into(),
    };
    assert!(matches!(
        unknown.unscoped_at(&definitions, 9, || false),
        FieldResolution::UnknownRoot
    ));
    for value in [
        "name.name",
        "product.name.name",
        "product..name",
        "product.missing.name",
    ] {
        let path = FieldPath {
            value,
            start: 0.into(),
        };
        assert!(matches!(
            path.unscoped_at(&definitions, value.len() as u32, || false),
            FieldResolution::Unresolved
        ));
    }
}

#[test]
fn duplicate_entity_names_require_a_unique_field_or_converging_paths() {
    let definitions = [
        Definition {
            name: "product".into(),
            kind: "entity".into(),
            ..Definition::default()
        },
        definition("product", "media"),
        definition("media", "media"),
    ];
    assert!(unique_entity_definition(&definitions, "product").is_none());
    let path = FieldPath {
        value: "product.cover.name",
        start: 0.into(),
    };
    // Do not pick one of the two entity declarations at the prefix.
    assert!(path.unscoped_at(&definitions, 2, || false).step().is_none());
    let step = path.unscoped_at(&definitions, 10, || false).step().unwrap();
    assert_eq!(step.field.unwrap().name, "cover");
    let relative = FieldPath {
        value: "cover.na",
        start: 0.into(),
    };
    let step = relative
        .resolve_scoped_at(&definitions, "product", &[], true, 8)
        .unwrap();
    assert_eq!(step.definition.name, "media");
    assert!(step.field.is_none());

    let mut overlapping = definitions;
    overlapping[0] = definition("product", "media");
    assert!(
        path.unscoped_at(&overlapping, 10, || false)
            .step()
            .is_none()
    );
    let leaf = path.unscoped_at(&overlapping, 16, || false).step().unwrap();
    assert_eq!(leaf.field.unwrap().name, "name");
}

#[test]
fn unscoped_path_stays_unresolved_when_another_entity_has_scalar_field_of_same_name() {
    let definitions = [
        definition("product", "media"),
        definition("media", "media"),
        Definition {
            name: "order".into(),
            kind: "entity".into(),
            fields: vec![Field {
                name: "cover".into(),
                type_: "JsonField".into(),
                association: false,
                ..Field::default()
            }],
            ..Definition::default()
        },
    ];
    let path = FieldPath {
        value: "cover.customJsonKey",
        start: 0.into(),
    };
    assert!(matches!(
        path.unscoped_at(&definitions, 6, || false),
        FieldResolution::Unresolved
    ));
}

#[test]
fn fakes_in_tests_do_not_make_a_real_entity_ambiguous() {
    let at = |file: &str, kind: &str| Definition {
        file: file.into(),
        kind: kind.into(),
        ..definition("product", "product")
    };
    let real = "/shop/src/Core/ProductDefinition.php";
    let unit = "/shop/tests/unit/ProductTest.php";
    let selected = |definitions: &[Definition]| {
        unique_entity_definition(definitions, "product").map(|found| found.file.clone())
    };
    for fake in [
        unit,
        "/shop/src/Core/Framework/Test/ProductDefinition.php",
        r"C:\shop\tests\ProductTest.php",
    ] {
        let definitions = [at(fake, "entity"), at(real, "entity"), at(unit, "entity")];
        assert_eq!(selected(&definitions).as_deref(), Some(real), "{fake}");
        let path = FieldPath {
            value: "product.name",
            start: 0.into(),
        };
        let step = path.unscoped_at(&definitions, 9, || false).step().unwrap();
        assert_eq!(step.definition.file, real);
    }
    // Only a directory marks a test, and another kind of record is no
    // replacement for an entity.
    assert_eq!(
        selected(&[at(real, "entity"), at("/shop/src/Tests.php", "entity")]),
        None
    );
    assert_eq!(
        selected(&[at(real, "translation"), at(unit, "entity")]).as_deref(),
        Some(unit)
    );
    // Without a real definition, one fake is usable and two are ambiguous.
    assert_eq!(selected(&[at(unit, "entity")]).as_deref(), Some(unit));
    assert_eq!(selected(&[at(unit, "entity"), at(unit, "entity")]), None);
}
