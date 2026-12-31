//! Tests of the i18n, Twig migration, static-prop, missing-prop and slot fixes.

use std::sync::Arc;
use swlsp_uriutil::filepath::join;

use swlsp_admin::VueComponentProp;
use swlsp_lsp::{Context, Inspection, TextDocument};
use swlsp_shopware::ResolvedVersion;
use swlsp_uriutil::file_uri as uri;

use super::fixes::{
    ADD_ADMIN_PROP_FIX_ID, BIND_ADMIN_PROP_FIX_ID, MIGRATE_ADMIN_SLOT_FIX_ID,
    MIGRATE_ADMIN_TWIG_COMPONENT_FIX_ID,
};
use super::new_admin_inspections;
use super::tests::{Fixture, vue_component};
use crate::inspections::EDIT_FIX_ID;
use crate::inspections::test_support::{check_diagnostics, check_fix, fix_context};

#[allow(clippy::field_reassign_with_default)]
pub(super) fn known_version(major: i64, minor: i64, patch: i64) -> ResolvedVersion {
    let mut version = ResolvedVersion::default();
    version.known = true;
    version.version.major = major;
    version.version.minor = minor;
    version.version.patch = patch;
    version
}

fn reparse_errors(document: &TextDocument, updated: &str) -> usize {
    TextDocument::new(document.uri.clone(), updated, 2)
        .parse_errors()
        .len()
}

#[test]
fn admin_i18n_tc_inspection_builds_lossless_callee_rewrite() {
    let fixture = Fixture::new();
    let admin_root = fixture.path("Resources/app/administration/src");
    // `$t(key, count)` pluralizes from 6.7 on. Where the code may still run
    // on an older Administration, only a call with just the key is touched.
    let older = fixture.inspection();
    check_diagnostics(
        older.as_ref(),
        &uri(&join(&[&admin_root, "component.js"])),
        "this.$tc('translation.key', count); this.{|admin.vue-i18n.tc-deprecated:$tc|}('translation.key');",
    );
    check_diagnostics(
        older.as_ref(),
        &uri(&join(&[&admin_root, "component.html.twig"])),
        "{{ $tc('translation.key', count) }}{{ {|admin.vue-i18n.tc-deprecated:$tc|}('translation.key') }}",
    );
    let inspection: Arc<dyn Inspection> = Arc::new(crate::inspections::test_support::Combined(
        new_admin_inspections(None, known_version(6, 7, 0)),
    ));
    for (file, before, expected) in [
        (
            "component.js",
            "this.{|admin.vue-i18n.tc-deprecated:$tc|}('translation.key', count);",
            "this.$t('translation.key', count);",
        ),
        (
            "component.html.twig",
            "{{ {|admin.vue-i18n.tc-deprecated:$tc|}( 'translation.key' ) }}",
            "{{ $t( 'translation.key' ) }}",
        ),
        (
            "component.html.twig",
            r#"<sw-card :title="{|admin.vue-i18n.tc-deprecated:$tc|}('a.b')"></sw-card>"#,
            r#"<sw-card :title="$t('a.b')"></sw-card>"#,
        ),
        (
            "component.html.twig",
            r#"<i v-tooltip="{ message: {|admin.vue-i18n.tc-deprecated:$tc|}('a.b'), disabled: x }"></i>"#,
            r#"<i v-tooltip="{ message: $t('a.b'), disabled: x }"></i>"#,
        ),
        (
            "component.html.twig",
            r#"<i @click="a = 1; show({|admin.vue-i18n.tc-deprecated:$tc|}('a.b', n, { ä: 'ü' }))"></i>"#,
            r#"<i @click="a = 1; show($t('a.b', { ä: 'ü' }, n))"></i>"#,
        ),
        (
            "component.vue",
            r#"<template><i :title="{|admin.vue-i18n.tc-deprecated:$tc|}('a.b')"></i></template>"#,
            r#"<template><i :title="$t('a.b')"></i></template>"#,
        ),
        (
            "component.js",
            "this.{|admin.vue-i18n.tc-deprecated:$tc|}('a.b', 0, { name: this.name });",
            "this.$t('a.b', { name: this.name }, 0);",
        ),
        (
            "component.js",
            "this.{|admin.vue-i18n.tc-deprecated:$tc|}('a.b', 1, { locale: 'de-DE' });",
            "this.$t('a.b', 1, { locale: 'de-DE' });",
        ),
        (
            "component.js",
            "this.{|admin.vue-i18n.tc-deprecated:$tc|}('a.b', 1, 'de-DE');",
            "this.$t('a.b', 1, { locale: 'de-DE' });",
        ),
        (
            "component.js",
            "this.{|admin.vue-i18n.tc-deprecated:$tc|}('a.b', 1, 'de-DE', { name });",
            "this.$t('a.b', { name }, { plural: 1, locale: 'de-DE' });",
        ),
        (
            "component.js",
            "this.{|admin.vue-i18n.legacy-argument-order:$t|}('a.b', 0, { name });",
            "this.$t('a.b', { name }, 0);",
        ),
    ] {
        let uri = uri(&join(&[&admin_root, file]));
        let (document, problems) = check_diagnostics(inspection.as_ref(), &uri, before);
        assert_eq!(problems[0].fixes.len(), 1);
        assert_eq!(problems[0].fixes[0].id.0, EDIT_FIX_ID);
        check_fix(inspection.as_ref(), &uri, before, EDIT_FIX_ID, expected);
        assert_eq!(reparse_errors(&document, expected), 0);
    }
    let script = uri(&join(&[&admin_root, "component.js"]));
    // A variable after the plural count can be parameters or a locale.
    let (_, problems) = check_diagnostics(
        inspection.as_ref(),
        &script,
        "this.{|admin.vue-i18n.tc-deprecated:$tc|}('a.b', 1, values);",
    );
    assert!(problems[0].fixes.is_empty());
    check_diagnostics(
        inspection.as_ref(),
        &script,
        "this.$t('a.b', { name }, 1); this.$t('a.b', 1, { locale }); this.$t('a.b', 1); this.$t('a.b', ...args);",
    );
    check_diagnostics(older.as_ref(), &script, "this.$t('a.b', 0, { name });");
}

#[test]
fn admin_twig_migration_inspection_builds_versioned_fix() {
    let fixture = Fixture::new();
    fixture.save(vue_component! {
        name: "sw-text-field".into(),
        file_path: fixture.path("sw-text-field.ts"),
        deprecated: "Use mt-text-field instead.".into(),
    });
    let uri = uri(&fixture.path("src/Resources/app/administration/src/component.html.twig"));
    // No `admin.component.deprecated` problem: the migration owns the tag.
    let before = r#"<{|admin.twig.migration.text-field:sw-text-field|} :value="computedName"><template #label>{{ $t('name') }}</template></sw-text-field>"#;
    let inspection: Arc<dyn Inspection> = Arc::new(crate::inspections::test_support::Combined(
        new_admin_inspections(Some(fixture.index.clone()), known_version(6, 7, 0)),
    ));
    let (document, problems) = check_diagnostics(inspection.as_ref(), &uri, before);
    assert_eq!(problems[0].fixes.len(), 1);
    assert_eq!(
        problems[0].fixes[0].id.0,
        MIGRATE_ADMIN_TWIG_COMPONENT_FIX_ID
    );
    let expected =
        r#"<mt-text-field :model-value="computedName" :label="$t('name')"></mt-text-field>"#;
    check_fix(
        inspection.as_ref(),
        &uri,
        before,
        MIGRATE_ADMIN_TWIG_COMPONENT_FIX_ID,
        expected,
    );
    assert_eq!(reparse_errors(&document, expected), 0);
}

#[test]
fn admin_twig_migration_inspection_reports_unsafe_without_fix() {
    let fixture = Fixture::new();
    fixture.save(vue_component! {
        name: "sw-card".into(),
        file_path: fixture.path("sw-card.ts"),
        deprecated: "tag:v6.8.0 - Will be removed, use mt-card instead.".into(),
    });
    let inspection: Arc<dyn Inspection> = Arc::new(crate::inspections::test_support::Combined(
        new_admin_inspections(Some(fixture.index.clone()), known_version(6, 7, 0)),
    ));
    let (_, problems) = check_diagnostics(
        inspection.as_ref(),
        &uri(&fixture.path("src/Resources/app/administration/src/component.html.twig")),
        "<{|admin.twig.migration.card:sw-card|} aiBadge>Content</sw-card>",
    );
    assert!(problems[0].fixes.is_empty());
}

#[test]
fn admin_twig_migration_inspection_owns_missing_legacy_component() {
    let fixture = Fixture::new();
    fixture.save(vue_component! {
        name: "unrelated-component".into(),
        file_path: fixture.path("component.ts"),
    });
    let inspection: Arc<dyn Inspection> = Arc::new(crate::inspections::test_support::Combined(
        new_admin_inspections(Some(fixture.index.clone()), known_version(6, 8, 0)),
    ));
    // No `admin.component.not-found` problem: the migration owns the tag.
    let (_, problems) = check_diagnostics(
        inspection.as_ref(),
        &uri(&fixture.path("src/Resources/app/administration/src/component.html.twig")),
        "<{|admin.twig.migration.loader:sw-loader|} />",
    );
    assert_eq!(problems[0].message, "sw-loader is removed; use mt-loader");
}

#[test]
fn admin_twig_migration_inspection_follows_the_registered_component() {
    let fixture = Fixture::new();
    // Shopware keeps replaced components as compatibility wrappers: some
    // carry a deprecation note, some do not.
    fixture.save(vue_component! {
        name: "sw-switch-field".into(),
        file_path: fixture.path("sw-switch-field.ts"),
        deprecated: "tag:v6.8.0 - Will be removed, use mt-switch instead.".into(),
    });
    fixture.save(vue_component! {
        name: "sw-loader".into(),
        file_path: fixture.path("sw-loader.ts"),
    });
    let inspection: Arc<dyn Inspection> = Arc::new(crate::inspections::test_support::Combined(
        new_admin_inspections(Some(fixture.index.clone()), known_version(6, 7, 0)),
    ));
    let uri = uri(&fixture.path("src/Resources/app/administration/src/component.html.twig"));

    // Deprecated and still registered: a warning that says so, and no
    // second `admin.component.deprecated` problem.
    let (_, problems) = check_diagnostics(
        inspection.as_ref(),
        &uri,
        "<{|admin.twig.migration.switch-field:sw-switch-field|} />",
    );
    assert_eq!(
        problems[0].message,
        "sw-switch-field is deprecated (tag:v6.8.0 - Will be removed, use mt-switch instead); \
         use mt-switch and review props, events, and slots"
    );
    assert_eq!(
        problems[0].severity,
        Some(swlsp_lsp_protocol::DiagnosticSeverity::WARNING)
    );

    // Registered without a deprecation note: nothing to report.
    check_diagnostics(inspection.as_ref(), &uri, "<sw-loader />");
}

#[test]
fn admin_inspection_adapts_what_a_renamed_tag_kept() {
    let fixture = Fixture::new();
    let prop = |name: &str| VueComponentProp {
        name: name.into(),
        ..Default::default()
    };
    fixture.save(vue_component! {
        name: "mt-text-field".into(),
        file_path: fixture.path("MtTextField.d.ts"),
        props: vec![prop("modelValue"), prop("label")],
    });
    fixture.save(vue_component! {
        name: "mt-button".into(),
        file_path: fixture.path("MtButton.d.ts"),
        props: vec![
            VueComponentProp {
                type_: "string".into(),
                allowed_values: vec!["primary".into(), "critical".into()],
                allowed_values_complete: true,
                ..prop("variant")
            },
            prop("ghost"),
        ],
    });
    // Nothing is known about its props.
    fixture.save(vue_component! {
        name: "mt-textarea".into(),
        file_path: fixture.path("MtTextarea.d.ts"),
    });
    let uri = uri(&fixture.path("src/Resources/app/administration/src/component.html.twig"));
    let inspection: Arc<dyn Inspection> = Arc::new(crate::inspections::test_support::Combined(
        new_admin_inspections(Some(fixture.index.clone()), known_version(6, 7, 0)),
    ));
    for (before, after) in [
        (
            r#"<mt-text-field {|admin.component.replaced-api::value|}="a" />"#,
            r#"<mt-text-field :model-value="a" />"#,
        ),
        (
            r#"<mt-text-field v-model="a" {|admin.component.duplicate-binding:v-model|}="a" />"#,
            r#"<mt-text-field v-model="a" />"#,
        ),
        (
            r#"<mt-button variant="{|admin.component.invalid-prop-value:ghost|}">a</mt-button>"#,
            r#"<mt-button variant="primary" ghost>a</mt-button>"#,
        ),
        (
            r#"<mt-button variant="{|admin.component.invalid-prop-value:ghost-danger|}" ghost />"#,
            r#"<mt-button variant="critical" ghost />"#,
        ),
        (
            r#"<mt-button variant="{|admin.component.invalid-prop-value:danger|}" />"#,
            r#"<mt-button variant="critical" />"#,
        ),
    ] {
        let (_, problems) = check_diagnostics(inspection.as_ref(), &uri, before);
        assert_eq!(problems[0].fixes.len(), 1, "{before}");
        let fix = problems[0].fixes[0].id.0.clone();
        check_fix(inspection.as_ref(), &uri, before, &fix, after);
    }
    check_diagnostics(inspection.as_ref(), &uri, r#"<mt-textarea :value="a" />"#);
}

#[test]
fn admin_checkbox_binding_depends_on_the_oldest_release() {
    let fixture = Fixture::new();
    let prop = |name: &str| VueComponentProp {
        name: name.into(),
        ..Default::default()
    };
    fixture.save(vue_component! {
        name: "mt-checkbox".into(),
        file_path: fixture.path("MtCheckbox.d.ts"),
        props: vec![prop("checked"), prop("modelValue")],
    });
    let uri = uri(&fixture.path("src/Resources/app/administration/src/component.html.twig"));
    for (patch, model) in [(4, "v-model:checked"), (5, "v-model")] {
        let inspection: Arc<dyn Inspection> = Arc::new(crate::inspections::test_support::Combined(
            new_admin_inspections(Some(fixture.index.clone()), known_version(6, 7, patch)),
        ));
        for before in [
            r#"<{|admin.twig.migration.checkbox-field:sw-checkbox-field|} v-model:value="a" />"#,
            r#"<mt-checkbox {|admin.component.replaced-api:v-model:value|}="a" />"#,
        ] {
            let (_, problems) = check_diagnostics(inspection.as_ref(), &uri, before);
            let fix = problems[0].fixes[0].id.0.clone();
            let after = format!(r#"<mt-checkbox {model}="a" />"#);
            check_fix(inspection.as_ref(), &uri, before, &fix, &after);
        }
    }
}

#[test]
fn admin_twig_migration_inspection_needs_the_new_component() {
    use swlsp_lsp::QuickFix;
    use swlsp_lsp_protocol::DiagnosticSeverity;
    let fixture = Fixture::new();
    for name in ["sw-empty-state", "sw-radio-field"] {
        fixture.save(vue_component! {
            name: name.into(),
            file_path: fixture.path(&format!("{name}.ts")),
            deprecated: "tag:v6.9.0 - Will be removed.".into(),
        });
    }
    let uri = uri(&fixture.path("src/Resources/app/administration/src/component.html.twig"));
    let source = r#"<{|admin.twig.migration.empty-state:sw-empty-state|} title="a" /><{|admin.twig.migration.radio-field:sw-radio-field|} :options="b" />"#;
    let check = |patch: i64| {
        let inspection: Arc<dyn Inspection> = Arc::new(crate::inspections::test_support::Combined(
            new_admin_inspections(Some(fixture.index.clone()), known_version(6, 7, patch)),
        ));
        let (document, problems) = check_diagnostics(inspection.as_ref(), &uri, source);
        problems
            .iter()
            .map(|problem| {
                let context = fix_context(&document, problem, &problem.fixes[0], None);
                let presentation = super::fixes::AdminTwigComponentMigrationFix
                    .present(&swlsp_lsp::Context::background(), &context)
                    .expect("present")
                    .expect("quick fix");
                (problem.severity.expect("severity"), presentation.preferred)
            })
            .collect::<Vec<_>>()
    };
    // mt-empty-state came with 6.7.1, the radio group with 6.7.18. The radio
    // group always needs a review.
    let (hint, warning) = (DiagnosticSeverity::HINT, DiagnosticSeverity::WARNING);
    assert_eq!(check(0), [(hint, false), (hint, false)]);
    assert_eq!(check(1), [(warning, true), (hint, false)]);
    assert_eq!(check(18), [(warning, true), (warning, false)]);
}

#[test]
fn admin_twig_migration_inspection_waits_for_the_index() {
    // An empty index is no evidence that a component is gone.
    let fixture = Fixture::new();
    let inspection: Arc<dyn Inspection> = Arc::new(crate::inspections::test_support::Combined(
        new_admin_inspections(Some(fixture.index.clone()), known_version(6, 7, 0)),
    ));
    check_diagnostics(
        inspection.as_ref(),
        &uri(&fixture.path("src/Resources/app/administration/src/component.html.twig")),
        "<sw-loader /><sw-switch-field />",
    );
}

#[test]
fn admin_twig_migration_inspection_requires_known_target() {
    let fixture = Fixture::new();
    let uri = uri(&fixture.path("src/Resources/app/administration/src/component.html.twig"));
    for version in [ResolvedVersion::default(), known_version(6, 6, 9)] {
        let inspection: Arc<dyn Inspection> = Arc::new(crate::inspections::test_support::Combined(
            new_admin_inspections(Some(fixture.index.clone()), version),
        ));
        check_diagnostics(inspection.as_ref(), &uri, "<sw-loader />");
    }
}

#[test]
fn admin_static_prop_fix_binds_the_attribute() {
    let fixture = Fixture::new();
    fixture.index_file(
        &fixture.path("src/Resources/app/administration/src/component/sw-field/index.js"),
        "Component.register('sw-field', {\n    props: { count: Number },\n});",
    );
    let inspection = fixture.inspection();
    let uri = uri(&fixture.path("src/Resources/app/administration/src/view.html.twig"));
    let before = r#"<sw-field {|admin.component.static-prop-type:count="5"|}></sw-field>"#;
    let (_, problems) = check_diagnostics(inspection.as_ref(), &uri, before);
    assert_eq!(problems[0].fixes.len(), 1);
    assert_eq!(problems[0].fixes[0].id.0, BIND_ADMIN_PROP_FIX_ID);
    let presentation = check_fix(
        inspection.as_ref(),
        &uri,
        before,
        BIND_ADMIN_PROP_FIX_ID,
        r#"<sw-field :count="5"></sw-field>"#,
    );
    assert_eq!(presentation.title, "Bind 'count' as a Vue expression");
}

#[test]
fn admin_missing_prop_fix_is_a_snippet_command() {
    let fixture = Fixture::new();
    fixture.index_file(
        &fixture.path("src/Resources/app/administration/src/component/sw-button/index.js"),
        "Component.register('sw-button', {\n    props: { isActive: { type: Boolean, required: true } },\n});",
    );
    let inspection = fixture.inspection();
    let (document, problems) = check_diagnostics(
        inspection.as_ref(),
        &uri(&fixture.path("src/Resources/app/administration/src/view.html.twig")),
        "<{|admin.component.missing-required-prop:sw-button|}></sw-button>",
    );
    let problem = &problems[0];
    assert_eq!(problem.fixes[0].id.0, ADD_ADMIN_PROP_FIX_ID);
    let fix = inspection
        .quick_fixes()
        .into_iter()
        .find(|fix| fix.id().0 == ADD_ADMIN_PROP_FIX_ID)
        .unwrap();
    let context = fix_context(&document, problem, &problem.fixes[0], None);
    let presentation = fix
        .present(&Context::background(), &context)
        .unwrap()
        .unwrap();
    assert_eq!(presentation.title, "Add missing prop 'isActive'");
    let command = fix
        .as_command()
        .unwrap()
        .build_command(&Context::background(), &context)
        .unwrap()
        .unwrap();
    assert_eq!(command.command, "shopware.editor.insertSnippetAtPosition");
    assert_eq!(
        command.arguments,
        vec![
            serde_json::json!(document.uri),
            serde_json::json!(0),
            serde_json::json!(10),
            serde_json::json!(" :is-active=\"false$0\""),
        ]
    );
}

#[test]
fn admin_slot_migration_fix_replaces_the_template_tag() {
    let fixture = Fixture::new();
    let inspection = fixture.inspection();
    let uri = uri(&fixture.path("Resources/app/administration/component.html.twig"));
    let before = r#"{|admin.slot-syntax-deprecated:<template slot="actions" slot-scope="{ item }">|}<button/></template>"#;
    let (_, problems) = check_diagnostics(inspection.as_ref(), &uri, before);
    assert_eq!(problems[0].fixes[0].id.0, MIGRATE_ADMIN_SLOT_FIX_ID);
    check_fix(
        inspection.as_ref(),
        &uri,
        before,
        MIGRATE_ADMIN_SLOT_FIX_ID,
        r#"<template #actions="{ item }"><button/></template>"#,
    );
}

#[test]
fn admin_emit_fix_declares_the_event_where_the_component_lists_them() {
    let fixture = Fixture::new();
    let inspection: Arc<dyn Inspection> = Arc::new(crate::inspections::test_support::Combined(
        new_admin_inspections(None, known_version(6, 7, 0)),
    ));
    let uri = uri(&fixture.path("Resources/app/administration/src/component.js"));
    let emit = "this.$emit({|admin.component.undeclared-emit:'done'|});";
    for (before, after) in [
        // An existing list gets the event appended.
        (
            "Shopware.Component.register('a', {\n    emits: ['saved'],\n    methods: { run() { EMIT } },\n});\n",
            "Shopware.Component.register('a', {\n    emits: ['saved', 'done'],\n    methods: { run() { this.$emit('done'); } },\n});\n",
        ),
        (
            "Shopware.Component.register('a', {\n    emits: [],\n    methods: { run() { EMIT } },\n});\n",
            "Shopware.Component.register('a', {\n    emits: ['done'],\n    methods: { run() { this.$emit('done'); } },\n});\n",
        ),
        // A new option goes after the options that precede it by convention.
        (
            "export default {\n    template,\n\n    inject: ['repositoryFactory'],\n\n    methods: { run() { EMIT } },\n};\n",
            "export default {\n    template,\n\n    inject: ['repositoryFactory'],\n\n    emits: ['done'],\n\n    methods: { run() { this.$emit('done'); } },\n};\n",
        ),
        (
            "export default {\n    template\n};\nexport const other = { run() { this.$emit('x'); } };\nShopware.Component.register('b', {\n    name: 'b',\n    methods: { run() { EMIT } }\n});\n",
            "export default {\n    template\n};\nexport const other = { run() { this.$emit('x'); } };\nShopware.Component.register('b', {\n    name: 'b',\n\n    emits: ['done'],\n    methods: { run() { this.$emit('done'); } }\n});\n",
        ),
        // Without such an option it becomes the first one.
        (
            "export default {\n    methods: { run() { EMIT } },\n};\n",
            "export default {\n    emits: ['done'],\n\n    methods: { run() { this.$emit('done'); } },\n};\n",
        ),
    ] {
        let before = before.replace("EMIT", emit);
        let (document, problems) = check_diagnostics(inspection.as_ref(), &uri, &before);
        assert_eq!(problems[0].fixes.len(), 1, "{before}");
        let presentation = check_fix(
            inspection.as_ref(),
            &uri,
            &before,
            super::fixes::DECLARE_ADMIN_EMIT_FIX_ID,
            after,
        );
        assert!(presentation.preferred);
        assert_eq!(presentation.title, "Declare 'done' in the emits option");
        assert_eq!(reparse_errors(&document, after), 0);
    }
}

#[test]
fn admin_state_fix_rewrites_but_is_not_applied_on_its_own() {
    let fixture = Fixture::new();
    let inspection: Arc<dyn Inspection> = Arc::new(crate::inspections::test_support::Combined(
        new_admin_inspections(None, known_version(6, 7, 0)),
    ));
    let uri = uri(&fixture.path("Resources/app/administration/src/component.js"));
    for (before, after) in [
        (
            "{|admin.state.deprecated:Shopware.State.commit('context/setApiLanguageId', id)|};\n",
            "Shopware.Store.get('context').setApiLanguageId(id);\n",
        ),
        (
            "export default {\n    computed: {\n        {|admin.state.deprecated:...mapState('swProduct', ['product', 'loading'])|},\n    },\n};\n",
            "export default {\n    computed: {\n        product() {\n            return Shopware.Store.get('swProduct').product;\n        },\n        loading() {\n            return Shopware.Store.get('swProduct').loading;\n        },\n    },\n};\n",
        ),
    ] {
        let (document, _) = check_diagnostics(inspection.as_ref(), &uri, before);
        let presentation = check_fix(
            inspection.as_ref(),
            &uri,
            before,
            crate::inspections::REWRITE_NODE_FIX_ID,
            after,
        );
        // The store may not have the action or property: a person decides.
        assert!(!presentation.preferred);
        assert_eq!(reparse_errors(&document, after), 0);
    }
}

#[test]
fn legacy_hook_fix_only_replaces_the_method_name() {
    let inspection = crate::inspections::test_support::Combined(new_admin_inspections(
        None,
        known_version(6, 7, 0),
    ));
    check_fix(
        &inspection,
        "file:///plugin/src/Resources/app/administration/src/main.js",
        "Component.register('x', { {|admin.component.legacy-unmount:beforeDestroy|}() { this.stop(); } });",
        crate::inspections::REWRITE_NODE_FIX_ID,
        "Component.register('x', { beforeUnmount() { this.stop(); } });",
    );
}
