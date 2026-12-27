//! A response view uses the normal loader. Script helpers stay private to their app.
use super::{
    TestClient, file_uri, has_label, json, live_requests, suggestion, workspace_server, write_file,
};

const SCRIPT: &str = "custom/apps/Demo/Resources/scripts/storefront-example/main.twig";
const VIEW: &str = "@Demo/storefront/card.html.twig";
const SOURCE: &str =
    "{% do hook.setResponse(services.response.render('@Demo/storefront/card.html.twig', {})) %}";

#[test]
fn script_render_uses_the_view_catalog_and_live_callers() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let target = file_uri(&write_file(
        root,
        "custom/apps/Demo/Resources/views/storefront/card.html.twig",
        "Card",
    ));
    write_file(
        root,
        "custom/apps/Demo/Resources/scripts/include/helpers.twig",
        "Helper",
    );
    let script = file_uri(&write_file(root, SCRIPT, SOURCE));
    let caller = file_uri(&write_file(
        root,
        "templates/page.html.twig",
        "{% include '@Demo/storefront/card.html.twig' %}",
    ));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");

    let mut send = live_requests(&client, &script);
    for marked in [
        "{{ services.response.render('<caret>') }}",
        "{{ services.response.render(parameters: {}, view: '@Demo/storefront/ca<caret>xx') }}",
        "{{ services.response.render('@Demo/storefront/ca<caret>",
    ] {
        let items = send("textDocument/completion", marked);
        let entry = suggestion(&items, VIEW);
        let (before, after) = marked.split_once("<caret>").unwrap();
        let start = before.rfind('\'').unwrap() + 1;
        let end = before.len() + after.find('\'').unwrap_or(0);
        assert_eq!(entry["textEdit"]["range"]["start"]["character"], start);
        assert_eq!(entry["textEdit"]["range"]["end"]["character"], end);
        let expected = if after.is_empty() {
            format!("{VIEW}'")
        } else {
            VIEW.to_owned()
        };
        assert_eq!(entry["textEdit"]["newText"], expected);
        assert!(!has_label(&items, "include/helpers.twig"));
    }
    let alias = "@Legacy/storefront/card.html.twig";
    let choices = send(
        "textDocument/completion",
        "{{ services.response.render('@Legacy/storefront/ca<caret>') }}",
    );
    assert!(has_label(&choices, alias), "{choices}");
    for name in [
        VIEW,
        "@Storefront/storefront/card.html.twig",
        "storefront/card.html.twig",
        alias,
    ] {
        let marked = SOURCE.replace(VIEW, &name.replace("card", "ca<caret>rd"));
        let result = send("textDocument/definition", &marked);
        assert_eq!(result[0]["uri"], target, "{result}");
    }
    let items = send(
        "textDocument/completion",
        "{% import 'include/<caret>' as h %}",
    );
    assert!(has_label(&items, "include/helpers.twig"));
    assert!(!has_label(&items, VIEW));
    drop(send);
    client.change(&script, 20, SOURCE);
    client.open(
        &caller,
        1,
        "{% include '@Demo/storefront/card.html.twig' %}",
    );
    let refs = || {
        client.call(
            "textDocument/references",
            json!({
                "textDocument": {"uri": caller},
                "position": {"line": 0, "character": 16},
                "context": {"includeDeclaration": false}
            }),
        )
    };
    let hits = refs();
    let quoted = hits
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["uri"] == script)
        .unwrap_or_else(|| panic!("{hits}"));
    assert_eq!(
        quoted["range"]["start"]["character"],
        SOURCE.find(VIEW).unwrap()
    );
    client.change(&script, 21, &SOURCE.replace(VIEW, alias));
    assert!(
        refs()
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["uri"] == script)
    );
    let report = client.call(
        "textDocument/diagnostic",
        json!({"textDocument":{"uri":script}}),
    );
    assert!(
        !report.to_string().contains("twig.template.missing"),
        "{report}"
    );
    client.change(
        &script,
        22,
        &SOURCE.replace(VIEW, "@Demo/storefront/missing.html.twig"),
    );
    assert!(
        !refs()
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["uri"] == script)
    );
    let report = client.call(
        "textDocument/diagnostic",
        json!({"textDocument":{"uri":script}}),
    );
    let issue = report["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|diag| diag["code"] == "twig.template.missing")
        .unwrap_or_else(|| panic!("{report}"));
    assert_eq!(
        issue["range"]["start"]["character"],
        SOURCE.find(VIEW).unwrap()
    );
    assert!(
        issue["message"]
            .as_str()
            .unwrap()
            .contains("missing.html.twig")
    );
    for (i, source) in [
        SOURCE,
        "{{ services.response.render('storefront/' ~ path) }}",
        "{{ services.response.render(\"storefront/#{name}.twig\") }}",
        "{{ services.response.render(view, {key:'unknown.twig'}) }}",
        "{{ services.response.render(other('unknown.twig')) }}",
        "{{ other.response.render('unknown.twig') }}",
        "{{ services.other.render('unknown.twig') }}",
        "{% set services = local %}{{ services.response.render('unknown.twig') }}",
        "{{ services.response.render('unknown.twig",
    ]
    .into_iter()
    .enumerate()
    {
        client.change(&script, 30 + i as i32, source);
        let diagnostics = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":script}}),
        );
        assert!(
            !diagnostics.to_string().contains("twig.template.missing"),
            "{source} {diagnostics}"
        );
    }
    client.shutdown().unwrap();
}

#[test]
fn script_render_requires_the_app_scripts_domain_and_an_unshadowed_service() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    write_file(
        root,
        "custom/apps/Demo/Resources/views/storefront/card.html.twig",
        "Card",
    );
    let script = file_uri(&write_file(root, SCRIPT, SOURCE));
    let view = file_uri(&write_file(root, "templates/test.html.twig", SOURCE));
    for (uri, prefix, config) in [
        (&view, "", json!({})),
        (&script, "{% set services = local %}", json!({})),
        (
            &script,
            "",
            json!({"configuration":{"domains":{"shopware.appScripts":false}}}),
        ),
    ] {
        let server = workspace_server(root, cache.path());
        let client = TestClient::start(&server);
        client.initialize(root, config);
        client.wait_notification("shopware/indexingCompleted");
        let mut send = live_requests(&client, uri);
        let marked = format!("{prefix}{}", SOURCE.replace("card", "ca<caret>rd"));
        let items = send("textDocument/completion", &marked);
        assert!(!has_label(&items, VIEW), "{uri} {items}");
        let definition = send("textDocument/definition", &marked);
        assert!(
            !definition.to_string().contains("card.html.twig"),
            "{uri} {definition}"
        );
        drop(send);
        client.change(uri, 5, &marked.replace("ca<caret>rd", "missing"));
        let diagnostics = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":uri}}),
        );
        assert!(
            !diagnostics.to_string().contains("twig.template.missing"),
            "{diagnostics}"
        );
        client.shutdown().unwrap();
    }
}

#[test]
fn script_render_uses_indexed_views_without_reporting_missing_views_in_excluded_apps() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    write_file(
        root,
        "custom/apps/Demo/Resources/views/storefront/card.html.twig",
        "Card",
    );
    let fixture = file_uri(&write_file(
        root,
        "tests/fixtures/Demo/Resources/scripts/storefront-demo/main.twig",
        SOURCE,
    ));
    write_file(
        root,
        "tests/fixtures/Demo/Resources/views/storefront/fixture.html.twig",
        "Local",
    );
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let marked = SOURCE.replace("card", "ca<caret>rd");
    // Test apps are not scanned. An open script can still access
    // indexed views, but its own templates may be absent.
    let mut send = live_requests(&client, &fixture);
    let result = send("textDocument/definition", &marked);
    assert!(result.to_string().contains("card.html.twig"), "{result}");
    drop(send);
    client.change(&fixture, 3, &SOURCE.replace("card", "fixture"));
    let report = client.call(
        "textDocument/diagnostic",
        json!({"textDocument": {"uri": fixture}}),
    );
    assert!(
        !report.to_string().contains("twig.template.missing"),
        "{report}"
    );
    client.shutdown().unwrap();
}
