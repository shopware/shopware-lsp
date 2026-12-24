//! Local occurrences must agree across the full server's Twig and PHP providers.
use super::support::{
    TestClient, file_uri,
    occurrences::{check_symbol, highlights, references, rename},
    workspace_server, write_file,
};
use serde_json::json;
use swlsp_lsp::{fixture::parse, protocol_range};
use swlsp_syntax::LineIndex;

#[test]
fn twig_locals_share_highlights_references_and_rename_in_live_templates() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let uri = file_uri(&write_file(root, "templates/detail.html.twig", ""));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    client.open(&uri, 1, "");

    check_symbol(
        &client,
        &uri,
        2,
        r#"🔎{% for {|decl:section|} in cmsPage.sections %}
{% set sectionBgColor = {|ref:section|}.backgroundColor %}
{% for section in other %}{{ section }}{% endfor %}
{{ {|ref:section|}.section }}
{% else %}{{ section }}{% endfor %}"#,
        "row",
    );
    check_symbol(
        &client,
        &uri,
        3,
        r#"{% if dark %}{% set {|decl:color|} = 'black' %}
{% else %}{% set {|decl:color|} = 'white' %}{% endif %}
{{ {|ref:color|} }} {{ theme.color }} {{ 'color' }}"#,
        "accent",
    );
    let member = json!({"line":2,"character":21});
    assert!(highlights(&client, &uri, &member).is_null());

    for (version, marked) in [
        (4, "{% set color = 'red' %}{{ render({{|ref:color|}}) }}"),
        (
            5,
            "{% for color in colors %}{{ render({{|ref:color|}}) }}{% endfor %}",
        ),
    ] {
        let (source, keys) = parse(marked);
        client.change(&uri, version, &source);
        let declaration = json!({"line":0,"character":8});
        let shorthand = json!(protocol_range(&LineIndex::new(source), keys[0].range).start);
        let marks = highlights(&client, &uri, &declaration);
        assert_eq!(marks.as_array().unwrap().len(), 2);
        assert_eq!(marks[1]["range"]["start"], shorthand);
        assert_eq!(highlights(&client, &uri, &shorthand), marks);
        assert_eq!(
            references(&client, &uri, &shorthand, false),
            json!([{"uri":uri,"range":marks[1]["range"]}])
        );
        let edit = rename(&client, &uri, &shorthand, "accent");
        assert_eq!(
            edit,
            json!({"changes":{(&uri):[
                {"range":marks[0]["range"],"newText":"accent"},
                {"range":marks[1]["range"],"newText":"color: accent"}
            ]}})
        );
    }
    let (source, keys) =
        parse("{% set color = 'red' %}{{ render({{|key:color|}: 1, {|key:color|}: }) }}");
    client.change(&uri, 6, &source);
    let lines = LineIndex::new(source);
    for key in keys {
        let pos = json!(protocol_range(&lines, key.range).start);
        assert!(highlights(&client, &uri, &pos).is_null());
        assert!(rename(&client, &uri, &pos, "accent").is_null());
    }
    client.shutdown().unwrap();
}
