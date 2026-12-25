use serde_json::{Value, json};
use swlsp_admin::AdminComponentIndexer;
use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{CommandProvider, Context};

use super::*;

const ADMIN: &str = "/project/src/Resources/app/administration/src";

fn provider() -> (tempfile::TempDir, AdminComponentCatalogProvider) {
    let directory = tempfile::tempdir().unwrap();
    let index = AdminComponentIndexer::new(directory.path().to_str().unwrap(), None).unwrap();
    for (path, source) in [
        (
            "mixin/notification.js",
            "Mixin.register('notification', { methods: { notify() {} } });",
        ),
        (
            "component/sw-parent/index.js",
            "Component.register('sw-parent', {
    props: {
        /** Text above the field. */
        label: { type: String, required: true },
        size: { type: String, default: 'small', validValues: ['small', 'large'] },
        value: { type: String },
        variant: { type: String, default: 'plain' },
    },
    emits: ['update:value'],
});",
        ),
        (
            "component/sw-child/index.js",
            "Component.extend('sw-child', 'sw-parent', {
    mixins: [Mixin.getByName('notification')],
    props: { count: Number },
});",
        ),
        (
            "component/sw-grandchild/index.js",
            "Component.extend('sw-grandchild', 'sw-child', {});",
        ),
        (
            "a-extension/index.js",
            "Component.override('sw-child', {
    props: { overridden: Boolean },
    methods: { save() {} },
});",
        ),
        (
            "component/a-sw-child-list/index.js",
            "Component.register('a-sw-child-list', {});",
        ),
        (
            "component/a-spec/sw-child.spec.js",
            "Component.override('sw-child', { props: { stubbed: Boolean } });
Component.register('sw-child-stub', {});",
        ),
    ] {
        let path = format!("{ADMIN}/{path}");
        index
            .index(&ParsedFile::new(&path, source.as_bytes().to_vec()))
            .unwrap();
    }
    (
        directory,
        AdminComponentCatalogProvider::new(std::sync::Arc::new(index)),
    )
}

fn call(command: &str, params: Value) -> Result<Value, String> {
    let (_directory, provider) = provider();
    let ctx = Context::background();
    provider.commands(&ctx)[command](&ctx, Some(&params)).map_err(|error| error.to_string())
}

fn names(list: &Value) -> Vec<&str> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect()
}

fn named<'a>(list: &'a Value, name: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == name)
        .unwrap_or_else(|| panic!("{name} missing in {list}"))
}

#[test]
fn lists_components_by_match_quality_and_limit() {
    let listed = call(LIST_ADMIN_COMPONENTS_COMMAND, json!({"search": "SW-Child"})).unwrap();
    assert_eq!(listed["total"], 2);
    assert_eq!(
        names(&listed["components"]),
        ["sw-child", "a-sw-child-list"]
    );
    let child = &listed["components"][0];
    assert_eq!(child["extends"], "sw-parent");
    assert_eq!(child["overrides"], 1);
    assert_eq!(child["props"], 6);
    assert!(
        child["fileUri"]
            .as_str()
            .unwrap()
            .ends_with("/component/sw-child/index.js"),
        "{child}"
    );

    let words = call(LIST_ADMIN_COMPONENTS_COMMAND, json!({"search": "list sw"})).unwrap();
    assert_eq!(names(&words["components"]), ["a-sw-child-list"]);

    let limited = call(LIST_ADMIN_COMPONENTS_COMMAND, json!({"limit": 1})).unwrap();
    assert_eq!(limited["total"], 4);
    assert_eq!(limited["components"].as_array().unwrap().len(), 1);

    let error = call(LIST_ADMIN_COMPONENTS_COMMAND, json!({"limit": -1})).unwrap_err();
    assert!(error.contains("negative"), "{error}");
}

#[test]
fn describes_the_effective_contract_with_the_owners_of_inherited_parts() {
    let found = call(GET_ADMIN_COMPONENT_COMMAND, json!({"name": "sw-child"})).unwrap();
    let component = &found["component"];
    assert_eq!(component["extends"], json!(["sw-parent"]));
    assert_eq!(component["mixins"], json!(["notification"]));
    // The override sorts first by path but does not own the component.
    assert!(
        component["definitionUri"]
            .as_str()
            .unwrap()
            .ends_with("/component/sw-child/index.js"),
        "{component}"
    );
    let kinds: Vec<&str> = component["registrations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|registration| registration["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["extend", "override"]);

    let props = &component["props"];
    assert!(named(props, "count")["fileUri"].is_null());
    let label = named(props, "label");
    assert_eq!(label["required"], true);
    assert_eq!(label["description"], "Text above the field.");
    assert!(label["fileUri"].as_str().unwrap().contains("sw-parent"));
    let size = named(props, "size");
    assert_eq!(size["allowedValues"], json!(["small", "large"]));
    let overridden = named(props, "overridden");
    assert!(
        overridden["fileUri"]
            .as_str()
            .unwrap()
            .contains("a-extension")
    );
    // The default alone says nothing about the accepted values.
    assert!(named(props, "variant")["allowedValues"].is_null());
    named(&component["events"], "update:value");
    assert_eq!(
        component["models"],
        json!([{"directive": "v-model:value", "prop": "value", "event": "update:value"}])
    );
    named(&component["methods"], "notify");
    named(&component["methods"], "save");
}

#[test]
fn ignores_registrations_of_test_files() {
    let listed = call(LIST_ADMIN_COMPONENTS_COMMAND, json!({"search": "stub"})).unwrap();
    assert_eq!(listed["total"], 0);
    let found = call(GET_ADMIN_COMPONENT_COMMAND, json!({"name": "sw-child"})).unwrap();
    let component = &found["component"];
    assert_eq!(component["registrations"].as_array().unwrap().len(), 2);
    assert!(
        !names(&component["props"]).contains(&"stubbed"),
        "{component}"
    );
}

#[test]
fn walks_all_parents() {
    let found = call(
        GET_ADMIN_COMPONENT_COMMAND,
        json!({"name": "sw-grandchild"}),
    )
    .unwrap();
    assert_eq!(
        found["component"]["extends"],
        json!(["sw-child", "sw-parent"])
    );
}

#[test]
fn unknown_components_suggest_similar_names() {
    let found = call(GET_ADMIN_COMPONENT_COMMAND, json!({"name": "sw-chld"})).unwrap();
    assert!(found["component"].is_null());
    assert!(
        found["similar"]
            .as_array()
            .unwrap()
            .contains(&json!("sw-child")),
        "{found}"
    );
    assert!(call(GET_ADMIN_COMPONENT_COMMAND, json!({"name": " "})).is_err());
}
