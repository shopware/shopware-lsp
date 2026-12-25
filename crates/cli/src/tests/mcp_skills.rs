//! MCP Skills extension and the resource fallback for older clients.
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use rmcp::model::{SKILLS_EXTENSION_ID, SkillResource};
use serde_json::{Value, json};

use super::common::{McpClient, path, temp_dir, write};

const REVIEW: &str = "skill://shopware-store-review/SKILL.md";

#[test]
fn mcp_skills_match_shipped_files_and_round_trip_over_stdio() {
    let root = temp_dir();
    let mut client = McpClient::discover(root.path());
    let caps = &client.initialize["capabilities"];
    assert!(caps["resources"].is_object(), "{caps}");
    assert_eq!(caps["extensions"][SKILLS_EXTENSION_ID], json!({}));
    assert!(
        client.initialize["instructions"]
            .as_str()
            .unwrap()
            .contains(REVIEW)
    );

    let list = client.request("skills/list", json!({}));
    assert_eq!(list["result"]["resultType"], "complete", "{list}");
    assert!(list["result"]["ttlMs"].is_number());
    assert!(list["result"]["cacheScope"].is_string());
    assert!(list["result"]["nextCursor"].is_null());
    let skills = list["result"]["skills"].as_array().unwrap();
    let resources = client.request("resources/list", json!({}));
    let mut files = resources["result"]["resources"].as_array().unwrap().clone();
    files.retain(|file| file["uri"].as_str().unwrap().starts_with("skill://"));
    assert_eq!(files.len(), skills.len());
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("skills");
    let mut expected: BTreeSet<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    for (skill, resource) in skills.iter().zip(&files) {
        let name = skill["frontmatter"]["name"].as_str().unwrap();
        let uri = format!("skill://{name}/SKILL.md");
        assert!(expected.remove(&dir.join(name)), "unexpected skill {name}");
        assert_eq!(skill["uri"], uri);
        assert_eq!(resource["uri"], uri);
        assert_eq!(resource["name"], name);
        assert_eq!(resource["description"], skill["frontmatter"]["description"]);
        assert_eq!(resource["mimeType"], "text/markdown");

        let get = client.request("skills/get", json!({"uri": uri}));
        assert_eq!(get["result"]["resultType"], "complete", "{get}");
        assert_eq!(&get["result"]["skill"], skill);
        let text = read_markdown(&mut client, &uri);
        assert_eq!(
            text,
            fs::read_to_string(dir.join(name).join("SKILL.md")).unwrap()
        );
        assert_eq!(resource["size"], text.len());
        let file = SkillResource::from_bytes(&uri, text.as_bytes());
        assert_eq!(skill["resources"], json!([file]));
        let yaml = text.split("---").nth(1).unwrap();
        let frontmatter: Value =
            swlsp_parser_yaml::query::decode(&swlsp_parser_yaml::parse(yaml).root()).unwrap();
        assert_eq!(skill["frontmatter"], frontmatter);
    }
    assert!(expected.is_empty(), "unpublished skills: {expected:?}");
}

fn read_markdown(client: &mut McpClient, uri: &str) -> String {
    let response = client.request("resources/read", json!({"uri": uri}));
    let content = &response["result"]["contents"][0];
    assert_eq!(content["uri"], uri, "{response}");
    assert_eq!(content["mimeType"], "text/markdown");
    content["text"].as_str().unwrap().to_owned()
}

#[test]
fn mcp_skills_are_readable_as_resources_without_the_extension() {
    let root = temp_dir();
    write(
        &path(root.path(), "skills/shopware-store-review/SKILL.md"),
        "workspace shadow",
    );
    let mut client = McpClient::connect(root.path());
    assert!(client.initialize["capabilities"]["resources"].is_object());
    let listed = client.request("resources/list", json!({}));
    assert!(
        listed["result"]["resources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["uri"] == REVIEW)
    );
    assert_eq!(
        read_markdown(&mut client, REVIEW),
        include_str!("../../skills/shopware-store-review/SKILL.md")
    );
    let missing = client.request("resources/read", json!({"uri": "skill://missing/SKILL.md"}));
    assert_eq!(missing["error"]["code"], -32002, "{missing}");
}

#[test]
fn mcp_skills_only_serve_exact_published_uris() {
    let root = temp_dir();
    let mut client = McpClient::discover(root.path());
    for method in ["skills/list", "resources/list"] {
        let response = client.request(method, json!({"cursor": "bogus"}));
        assert_eq!(response["error"]["code"], -32602, "{response}");
    }
    for uri in [
        "skill://not-shipped/SKILL.md",
        "skill://shopware-store-review/../shopware-cart-review/SKILL.md",
        "skill://shopware-store-review/%2e%2e/SKILL.md",
        "skill://shopware-store-review/SKILL.md?extra",
        "file:///tmp/SKILL.md",
    ] {
        for method in ["skills/get", "resources/read"] {
            let response = client.request(method, json!({"uri": uri}));
            assert_eq!(response["error"]["code"], -32602, "{response}");
        }
    }
}

#[test]
fn mcp_skills_stay_hidden_in_an_inactive_workspace() {
    let root = temp_dir();
    let mut client = McpClient::connect_guarded(root.path());
    let caps = &client.initialize["capabilities"];
    assert!(caps["resources"].is_null());
    assert!(caps["extensions"][SKILLS_EXTENSION_ID].is_null());
    let list = client.request("resources/list", json!({}));
    assert_eq!(list["result"]["resources"], json!([]), "{list}");
    let response = client.request("resources/read", json!({"uri": REVIEW}));
    assert!(response["error"].is_object(), "{response}");
}
