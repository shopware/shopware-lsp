use super::{SCRIPT, TestClient, file_uri, fixture, json, workspace_server, write_file};

#[test]
fn search_result_reads_offer_only_confirmed_collection_delegates() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    let result = root.join("src/Result.php");
    let class = std::fs::read_to_string(&result).unwrap().replace(
        "public function getTotal()",
        "/** @deprecated */ public function first() {}
        /** @deprecated */ public function getElements(): array {}
        /** @deprecated */ public function add($x) {}
        public function getTotal()",
    );
    write_file(root, "src/Result.php", &class);
    let script = file_uri(&root.join(SCRIPT));
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    client.open(&script, 1, "");
    let prefix = "🔎 {% set r = services.repository.search('product', {}) %}";
    let report = || {
        client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":script}}),
        )
    };
    let actions_for = |issue: &serde_json::Value| {
        client.call(
            "textDocument/codeAction",
            json!({
                "textDocument": {"uri": script},
                "range": issue["range"],
                "context": {"diagnostics": [issue], "only": ["quickfix"]}
            }),
        )
    };
    for (n, (read, supported)) in [
        ("first", true),
        ("elements", true),
        ("first()", true),
        ("getElements()", true),
        ("first(1)", false),
        ("add(item)", false),
    ]
    .into_iter()
    .enumerate()
    {
        let version = 2 + n as i32 * 2;
        let src = format!("{prefix}{{{{ r.{read} }}}}");
        client.change(&script, version, &src);
        let diagnostics = report();
        let issue = diagnostics["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["code"] == "twig.member.deprecated")
            .unwrap_or_else(|| panic!("{src} {diagnostics}"));
        let actions = actions_for(issue);
        let migration = actions.as_array().unwrap().iter().find(|a| {
            a["title"]
                .as_str()
                .is_some_and(|title| title.starts_with("Use `entities."))
        });
        if !supported {
            assert!(migration.is_none(), "{read} {actions}");
            continue;
        }
        let action = migration.unwrap_or_else(|| panic!("{src} {actions}"));
        let edit = &action["edit"];
        let edits = edit["changes"]
            .get(&script)
            .unwrap_or(&edit["documentChanges"][0]["edits"]);
        assert_eq!(edits.as_array().unwrap().len(), 1);
        let change = &edits[0];
        assert_eq!(change["range"], issue["range"]);
        let name = read.trim_end_matches("()");
        assert_eq!(change["newText"], format!("entities.{name}"));
        let start = src[..src.rfind(read).unwrap()].encode_utf16().count();
        assert_eq!(change["range"]["start"]["character"], start);
        assert_eq!(change["range"]["end"]["character"], start + name.len());
        client.change(&script, version + 1, &src.replace("r.", "r.entities."));
        assert!(!report().to_string().contains("twig.member.deprecated"));
        assert!(!actions_for(issue).to_string().contains("Use `entities."));
    }
    client.shutdown().unwrap();
}
