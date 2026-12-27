use super::{SCRIPT, TestClient, file_uri, fixture, json, workspace_server, write_file};

#[test]
fn search_result_reads_offer_only_confirmed_collection_delegates() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    let methods = r"
        public function getIds(): array {}
        public function count(): int {}
        public function get($key) {}
        public function last() {}
        public function isEmpty(): bool {}
        public function map(\Closure $closure): array {}
        public function reduce(\Closure $closure, $initial = null) {}
        public function getCustomFieldsValues(string ...$fields): array {}
        public function slice(int $offset): static {}
        public function insert(int $pos, $item): void {}
        public function add($item): void {}
    ";
    let collection = std::fs::read_to_string(root.join("src/Collection.php")).unwrap();
    let collection = collection.replace(
        "public function first()",
        &format!(
            "{methods}
        /** @deprecated */ public function getKeys(): array {{}}
        public function getAt(int $index, $required) {{}}
        public function first()"
        ),
    );
    write_file(root, "src/Collection.php", &collection);
    let result = std::fs::read_to_string(root.join("src/Result.php")).unwrap();
    let deprecated = format!(
        "{methods}
        public function first() {{}}
        public function getElements(): array {{}}
        public function getKeys(): array {{}}
        public function getAt(int $index) {{}}
        public function has($key): bool {{}}
    "
    )
    .replace("public function", "/** @deprecated */ public function");
    let result = result.replace(
        "public function getTotal()",
        &format!("{deprecated}public function getTotal()"),
    );
    write_file(root, "src/Result.php", &result);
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
        ("ids", true),
        ("getIds()", true),
        ("count", true),
        ("count()", true),
        ("last", true),
        ("empty", true),
        ("get(item.id)", true),
        ("map(item => item.id)", true),
        ("reduce(callback, 0)", true),
        ("getCustomFieldsValues('foo', 'bar')", true),
        ("keys", false),        // deprecated on the target too
        ("has(id)", false),     // absent on the collection
        ("getAt(1)", false),    // incompatible target signature
        ("getAt(1, 2)", false), // too many arguments for the source
        ("first(1)", false),
        ("get", false),
        ("get()", false),
        ("get(key: id)", false),
        ("get(...ids)", false),
        ("get(id, id)", false),
        ("map(42)", false),
        ("map([])", false),
        ("get(id", false),
        ("slice(0)", false),
        ("insert(0, item)", false),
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
        let name = read.split('(').next().unwrap();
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
