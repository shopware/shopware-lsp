//! Tests of the component loading inspection and its fix.

use std::collections::HashMap;
use std::sync::Arc;

use swlsp_lsp::{Context, DocumentSnapshot, Inspection};
use swlsp_uriutil::file_uri as uri;

use super::component_loading::{LOAD_ADMIN_COMPONENT_LAZILY_FIX_ID, new_admin_component_loading};
use super::tests::Fixture;
use super::tests_fixes::known_version;
use crate::diagnostics::{AdminComponentLoadingAnalyzer, HEAVY_COMPONENT_BYTES, ProblemAnalyzer};
use crate::inspections::test_support::{
    StaticDocumentResolver, check_diagnostics, document, fix_context, inspect, quick_fix_with_id,
};

const SRC: &str = "Resources/app/administration/src";

fn inspection() -> Arc<dyn Inspection> {
    new_admin_component_loading(known_version(6, 5, 0))
}

/// A `data` option that makes any component heavy.
fn heavy() -> String {
    format!(
        "data() {{ return '{}'; }}",
        "x".repeat(HEAVY_COMPONENT_BYTES as usize)
    )
}

fn write(fixture: &Fixture, path: &str, source: &str) {
    let path = std::path::PathBuf::from(fixture.path(path));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, source).unwrap();
}

#[test]
fn reports_heavy_register_and_extend_calls() {
    let fixture = Fixture::new();
    let uri = uri(&fixture.path(&format!("{SRC}/main.js")));
    let source = "const { Component } = Shopware;
const shared = { HEAVY };
Component.register({|admin.component.sync-registration:'swag-inline'|}, { HEAVY });
Shopware.Component.extend({|admin.component.sync-registration:'swag-child'|}, 'swag-inline', { HEAVY });
Component.register({|admin.component.sync-registration:'swag-wrapped'|}, Component.wrapComponentConfig({ HEAVY }));
Component.register({|admin.component.sync-registration:'swag-constant'|}, shared);
Component.register('swag-light', { data() { return {}; } });
Component.register('swag-lazy', () => import('./lazy'));
Component.register('swag-unknown', imported);
Component.override('sw-product-detail', { HEAVY });
Component.register('swag-boot', { HEAVY });
Component.markComponentAsSync('swag-boot');
"
    .replace("HEAVY", &heavy());
    let (_, problems) = check_diagnostics(inspection().as_ref(), &uri, &source);
    assert!(
        problems[0]
            .message
            .starts_with("Component 'swag-inline' puts 5 KB"),
        "{}",
        problems[0].message
    );
}

#[test]
fn typed_constants_are_followed() {
    let fixture = Fixture::new();
    let source = "const config: ThisType<Modal> = { HEAVY };\nShopware.Component.register({|admin.component.sync-registration:'swag-modal'|}, config);\n"
        .replace("HEAVY", &heavy());
    check_diagnostics(
        inspection().as_ref(),
        &uri(&fixture.path(&format!("{SRC}/modal/index.ts"))),
        &source,
    );
}

#[test]
fn an_imported_template_counts_where_it_is_used() {
    let fixture = Fixture::new();
    let uri = uri(&fixture.path(&format!("{SRC}/card/index.js")));
    let source = "import template from './card.html.twig';
Shopware.Component.register('swag-card', { template });
Shopware.Component.register('swag-other', { render() {} });
";
    let document = document(&uri, source);
    let size = HEAVY_COMPONENT_BYTES as usize;
    let analyzer = AdminComponentLoadingAnalyzer::new(known_version(6, 5, 0));
    let mut revision = analyzer.input_revision(&document);
    // `{ template }` is 12 bytes of script.
    for (bytes, expected) in [(None, 0), (Some(size - 13), 0), (Some(size - 12), 1)] {
        if let Some(bytes) = bytes {
            write(
                &fixture,
                &format!("{SRC}/card/card.html.twig"),
                &"x".repeat(bytes),
            );
            let current = analyzer.input_revision(&document);
            assert_ne!(revision, current, "{bytes}");
            revision = current;
        }
        assert_eq!(
            inspect(inspection().as_ref(), &document).len(),
            expected,
            "{bytes:?}"
        );
    }
}

#[test]
fn needs_an_extension_script_and_shopware_6_5() {
    let fixture = Fixture::new();
    let source = "Shopware.Component.register('swag-a', { HEAVY });".replace("HEAVY", &heavy());
    let count = |inspection: Arc<dyn Inspection>, path: &str| {
        inspect(
            inspection.as_ref(),
            &document(&uri(&fixture.path(path)), &source),
        )
        .len()
    };
    let main = format!("{SRC}/main.js");
    assert_eq!(count(inspection(), &main), 1);
    assert_eq!(
        count(new_admin_component_loading(known_version(6, 4, 20)), &main),
        0
    );
    assert_eq!(
        count(
            new_admin_component_loading(swlsp_shopware::ResolvedVersion::default()),
            &main
        ),
        0
    );
    for path in [
        "vendor/shopware/administration/Resources/app/administration/src/main.js".to_owned(),
        format!("{SRC}/swag-a.spec.js"),
        "Resources/app/storefront/src/main.js".to_owned(),
    ] {
        assert_eq!(count(inspection(), &path), 0, "{path}");
    }
}

/// Runs the fix for `component` (relative to `src`) and returns the new
/// source of every changed file, or `None` when the fix is not offered.
fn fix(files: &[(&str, &str)], component: &str) -> Option<HashMap<String, String>> {
    let fixture = Fixture::new();
    let mut resolver = StaticDocumentResolver::default();
    let mut target = None;
    for (name, source) in files {
        let relative = format!("{SRC}/{name}");
        let source = source.replace("HEAVY", &heavy());
        write(&fixture, &relative, &source);
        let document = document(&uri(&fixture.path(&relative)), &source);
        if *name == component {
            target = Some(document.clone());
        }
        resolver.0.insert(
            document.uri.clone(),
            DocumentSnapshot {
                document,
                version: None,
            },
        );
    }
    let target = target.expect("component file");
    let inspection = inspection();
    let problems = inspect(inspection.as_ref(), &target);
    let problem = &problems[0];
    let context = fix_context(
        &target,
        problem,
        &problem.fixes[0],
        Some(Arc::new(resolver)),
    );
    let fix = quick_fix_with_id(inspection.as_ref(), LOAD_ADMIN_COMPONENT_LAZILY_FIX_ID);
    let presentation = fix.present(&Context::background(), &context).unwrap()?;
    assert!(!presentation.preferred);
    let plan = fix
        .as_rewrite()
        .unwrap()
        .build(&Context::background(), &context)
        .unwrap();
    let root = uri(&fixture.path(SRC));
    Some(
        plan.documents
            .iter()
            .map(|plan| {
                let updated = plan.apply().unwrap();
                assert!(document(&plan.uri, &updated).parse_errors().is_empty());
                let name = plan.uri.strip_prefix(&format!("{root}/")).unwrap();
                (name.to_owned(), updated.replace(&heavy(), "HEAVY"))
            })
            .collect(),
    )
}

#[test]
fn fix_exports_the_configuration_and_registers_it_where_it_was_imported() {
    let changed = fix(
        &[
            (
                "main.js",
                "import './component/swag-a';\nimport './component/swag-b';\nimport './module';\n",
            ),
            (
                "component/swag-a/index.js",
                "import template from './a.html.twig';\nimport './a.scss';\n\nconst { Component, Mixin } = Shopware;\n\n// The list.\nComponent.register('swag-a', {\n    template,\n    HEAVY,\n});\n",
            ),
        ],
        "component/swag-a/index.js",
    )
    .expect("fix");
    assert_eq!(
        changed["component/swag-a/index.js"],
        "import template from './a.html.twig';\nimport './a.scss';\n\nconst { Mixin } = Shopware;\n\n// The list.\nexport default {\n    template,\n    HEAVY,\n};\n"
    );
    assert_eq!(
        changed["main.js"],
        "import './component/swag-b';\nimport './module';\n\nShopware.Component.register('swag-a', () => import('./component/swag-a'));\n"
    );
}

#[test]
fn fix_keeps_registrations_together_and_handles_extend() {
    let changed = fix(
        &[
            (
                "module/index.ts",
                "import './swag-b';\nimport './acl';\n\nShopware.Component.register('swag-a', () => import('./swag-a'));\n",
            ),
            (
                "module/swag-b/index.ts",
                "const { Component } = Shopware;\n\nconst config: ThisType<B> = { HEAVY };\n\nComponent.extend('swag-b', 'swag-a', config);\n",
            ),
        ],
        "module/swag-b/index.ts",
    )
    .expect("fix");
    assert_eq!(
        changed["module/swag-b/index.ts"],
        "const config: ThisType<B> = { HEAVY };\n\nexport default config;\n"
    );
    assert_eq!(
        changed["module/index.ts"],
        "import './acl';\n\nShopware.Component.extend('swag-b', 'swag-a', () => import('./swag-b'));\nShopware.Component.register('swag-a', () => import('./swag-a'));\n"
    );
}

#[test]
fn fix_is_not_offered_when_the_file_cannot_load_later() {
    let main = ("main.js", "import './a';\n");
    for (reason, files) in [
        (
            "nothing imports it",
            vec![("a.js", "Shopware.Component.register('a', { HEAVY });")],
        ),
        (
            "two files import it",
            vec![
                main,
                ("other.js", "import './a';\n"),
                ("a.js", "Shopware.Component.register('a', { HEAVY });"),
            ],
        ),
        (
            "it registers a module as well",
            vec![
                main,
                (
                    "a.js",
                    "Shopware.Component.register('a', { HEAVY });\nShopware.Module.register('m', {});",
                ),
            ],
        ),
        (
            "it imports another component for its effects",
            vec![
                main,
                (
                    "a.js",
                    "import './child';\nShopware.Component.register('a', { HEAVY });",
                ),
            ],
        ),
        (
            "it registers conditionally",
            vec![
                main,
                (
                    "a.js",
                    "if (enabled) { Shopware.Component.register('a', { HEAVY }); }",
                ),
            ],
        ),
    ] {
        assert!(fix(&files, "a.js").is_none(), "{reason}");
    }
}

#[test]
fn fix_replaces_the_last_import_in_place() {
    for (before, after) in [
        (
            "import './acl';\nimport './a';\n",
            "import './acl';\n\nShopware.Component.register('a', () => import('./a'));\n",
        ),
        (
            "import './a';\n",
            "Shopware.Component.register('a', () => import('./a'));\n",
        ),
    ] {
        let changed = fix(
            &[
                ("main.js", before),
                (
                    "a.js",
                    "Shopware.Component.register('a', { HEAVY });\n\nfunction helper() {}\n",
                ),
            ],
            "a.js",
        )
        .expect("fix");
        assert_eq!(changed["main.js"], after);
        assert_eq!(
            changed["a.js"],
            "export default { HEAVY };\n\nfunction helper() {}\n"
        );
    }
}
