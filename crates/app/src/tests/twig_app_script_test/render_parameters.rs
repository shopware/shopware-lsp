//! Values a script passes to `services.response.render()` type its view.
use super::{
    TestClient, Value, file_uri, has_label, json, live_requests,
    repository::{SCRIPT, fixture},
    workspace_server, write_file,
};
use std::path::Path;

const LISTING: &str = "custom/apps/Demo/Resources/views/listing.html.twig";
const SOURCE: &str = "{% set result = services.repository.search('product', {}) %}
{% set response = services.response.render('@Demo/listing.html.twig', {
    products: result.entities
}) %}";
const MEMBER: &str = "{% for product in products %}{{ product.<caret> }}{% endfor %}";
const OTHER: &str = "custom/apps/Demo/Resources/scripts/sample/other.twig";

fn start(root: &Path, cache: &Path, options: Value) -> TestClient {
    let server = workspace_server(root, cache);
    let client = TestClient::start(&server);
    client.initialize(root, options);
    client.wait_notification("shopware/indexingCompleted");
    client
}

#[test]
fn response_parameters_type_the_view_from_saved_and_open_scripts() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    let script = file_uri(&write_file(root, SCRIPT, SOURCE));
    let view = file_uri(&write_file(root, LISTING, ""));
    let client = start(root, cache.path(), json!({}));
    let mut send = live_requests(&client, &view);

    let items = send("textDocument/completion", MEMBER);
    assert!(has_label(&items, "productNumber"), "{items}");
    let hover = send(
        "textDocument/hover",
        "{% for product in products %}{{ pro<caret>duct }}{% endfor %}",
    );
    let text = hover["contents"]["value"].as_str().unwrap();
    assert!(text.contains(r"App\Item"), "{text}");
    let hover = send("textDocument/hover", "{{ prod<caret>ucts }}");
    let text = hover["contents"]["value"].as_str().unwrap();
    assert!(
        text.contains("render `products: result.entities`"),
        "{text}"
    );
    assert!(text.contains("main.twig:3"), "{text}");
    let target = send(
        "textDocument/definition",
        "{% for product in products %}{{ product.productNu<caret>mber }}{% endfor %}",
    );
    assert_eq!(target[0]["uri"], file_uri(&root.join("src/Item.php")));

    client.open(&script, 1, SOURCE);
    let search = "{% set result = services.repository.search('product', {}) %}";
    for (version, (call, typed)) in [
        (
            "services.response.render(parameters: {products: result.entities}, view: '@Demo/listing.html.twig')",
            true,
        ),
        (
            "services.response.render('@Storefront/listing.html.twig', {'products': result})",
            true,
        ),
        // The script's own variables stay private to it.
        ("services.response.render('@Demo/listing.html.twig')", false),
        (
            "services.response.render('@Demo/listing.html.twig', {items: products})",
            false,
        ),
        (
            "services.response.render('@Demo/listing.html.twig', other)",
            false,
        ),
        (
            "services.response.render('@Demo/listing.html.twig', {products: result, (key): 1})",
            false,
        ),
        (
            "services.response.render('@Demo/other.html.twig', {products: result})",
            false,
        ),
        (
            "local.response.render('@Demo/listing.html.twig', {products: result})",
            false,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("{search}{{% set products = result %}}{{% do {call} %}}");
        client.change(&script, version as i32 + 2, &source);
        let items = send("textDocument/completion", MEMBER);
        assert_eq!(has_label(&items, "productNumber"), typed, "{call}: {items}");
    }
    for (version, source) in [
        "{% set products = services.repository.search('product', {}) %}{% do services.response.render('@Demo/listing.html.twig', {products}) %}",
        "{% set products = services.repository.search('product', {}) %}{% set data = {products} %}{% set products = null %}{% do services.response.render('@Demo/listing.html.twig', data) %}",
    ]
    .into_iter()
    .enumerate()
    {
        client.change(&script, version as i32 + 20, source);
        let items = send("textDocument/completion", MEMBER);
        assert!(has_label(&items, "productNumber"), "{source}: {items}");
    }
    client.change(&script, 30, "");
    let items = send("textDocument/completion", MEMBER);
    assert!(!has_label(&items, "productNumber"), "{items}");
    client.close_document(&script);
    let items = send("textDocument/completion", MEMBER);
    assert!(has_label(&items, "productNumber"), "{items}");
    drop(send);
    client.shutdown().unwrap();

    // A cached start reads the same references; the domain turns them off.
    for (options, typed) in [
        (json!({}), true),
        (
            json!({"configuration":{"domains":{"shopware.appScripts":false}}}),
            false,
        ),
    ] {
        let client = start(root, cache.path(), options);
        let mut send = live_requests(&client, &view);
        let items = send("textDocument/completion", MEMBER);
        assert_eq!(has_label(&items, "productNumber"), typed, "{items}");
        drop(send);
        client.shutdown().unwrap();
    }
}

#[test]
fn response_parameters_join_other_callers_in_diagnostics_and_generated_types() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    write_file(root, SCRIPT, SOURCE);
    let other = file_uri(&write_file(
        root,
        OTHER,
        "{% do services.response.render('@Demo/listing.html.twig', {products: unknown}) %}",
    ));
    // The PHP render makes the context known, so undefined names are reported.
    write_file(
        root,
        "src/C.php",
        "<?php class C { function page() { return $this->render('@Demo/listing.html.twig', ['title' => 'x']); } }",
    );
    let view = file_uri(&write_file(root, LISTING, ""));
    let client = start(
        root,
        cache.path(),
        json!({"configuration":{"diagnostics":{"rules":{
            "twig.variable.undefined":"error", "twig.member.missing":"error"
        }}}}),
    );
    let source = "{{ title }}{{ nothing }}{% for product in products %}{{ product.productNumber }}{{ product.absent }}{% endfor %}";
    client.open(&view, 1, source);
    let found = || -> Vec<(String, String)> {
        let report = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":view}}),
        );
        report["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| {
                ["twig.variable.undefined", "twig.member.missing"]
                    .contains(&d["code"].as_str().unwrap_or_default())
            })
            .map(|d| {
                let at = |edge: &str| d["range"][edge]["character"].as_u64().unwrap() as usize;
                (
                    d["code"].as_str().unwrap().to_owned(),
                    source[at("start")..at("end")].to_owned(),
                )
            })
            .collect()
    };
    let undefined = ("twig.variable.undefined".to_owned(), "nothing".to_owned());
    let missing = ("twig.member.missing".to_owned(), "absent".to_owned());
    // One caller of unknown type keeps strict inference quiet.
    assert_eq!(found(), std::slice::from_ref(&undefined));
    client.open(
        &other,
        1,
        "{% do services.response.render('@Demo/listing.html.twig', {products: services.repository.search('product', {}).entities}) %}",
    );
    // Diagnostics of the view are recomputed with its next version.
    client.change(&view, 2, source);
    assert_eq!(found(), [undefined, missing]);

    let actions = client.call(
        "textDocument/codeAction",
        json!({
            "textDocument":{"uri":view},
            "range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},
            "context":{"only":["refactor.rewrite"],"diagnostics":[]}
        }),
    );
    let text = actions.to_string();
    // Each render omits what the other passes.
    assert!(text.contains("title?: 'string'"), "{actions}");
    assert!(text.contains("products?: "), "{actions}");
    client.shutdown().unwrap();
}
