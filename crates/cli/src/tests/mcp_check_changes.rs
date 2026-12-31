//! The tool that checks what the changes of an agent broke.

use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};

use super::common::{McpClient, path, temp_dir, write};

const TOOL: &str = "shopware_check_changes";

const MAILER: &str = "<?php
namespace Acme;

class Mailer
{
    public function send(): void
    {
    }

    public function sendLater(): void
    {
    }
}
";

const CALLERS: &str = "<?php
namespace Acme;

class Newsletter
{
    public function run(Mailer $mailer): void
    {
        $mailer->sendLater();
        $mailer->neverExisted();
    }
}
";

fn git(directory: &Path, arguments: &[&str]) {
    let output = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args([
            "-c",
            "init.defaultBranch=main",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(arguments)
        .current_dir(directory)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {arguments:?}: {output:?}");
}

fn commit(directory: &Path) {
    git(directory, &["add", "--all"]);
    git(directory, &["commit", "--quiet", "--message", "test"]);
}

/// A project with one commit.
fn project() -> tempfile::TempDir {
    let root = temp_dir();
    for (file, source) in [
        (
            "composer.json",
            r#"{"autoload":{"psr-4":{"Acme\\":"src/"}}}"#,
        ),
        ("src/Mailer.php", MAILER),
        ("src/Newsletter.php", CALLERS),
    ] {
        write(&path(root.path(), file), source);
    }
    git(root.path(), &["init", "--quiet"]);
    commit(root.path());
    root
}

fn problems(answer: &Value) -> Vec<(String, String)> {
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    answer["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|problem| (text(&problem["path"]), text(&problem["message"])))
        .collect()
}

#[test]
fn mcp_check_changes_finds_the_callers_of_a_removed_method() {
    let root = project();
    let mut client = McpClient::connect(root.path());
    let clean = client.call_ok(TOOL, json!({}));
    assert_eq!(clean["changedFiles"], json!([]));
    assert_eq!(clean["total"], 0);

    // Written right before the call, so the file watcher has not seen it yet.
    write(
        &path(root.path(), "src/Mailer.php"),
        &MAILER.replace("sendLater", "queue"),
    );
    let answer = client.call_ok(TOOL, json!({}));
    assert_eq!(
        answer["changedFiles"],
        json!([{"path": "src/Mailer.php", "change": "modified"}])
    );
    assert_eq!(answer["dependentFiles"], 1);
    let found = problems(&answer);
    assert_eq!(found.len(), 1, "{answer}");
    assert_eq!(found[0].0, "src/Newsletter.php");
    assert!(found[0].1.contains("sendLater"));
    assert_eq!(answer["problems"][0]["line"], 8);
    assert_eq!(answer["problems"][0]["concerns"], json!(["sendLater"]));
    // The call of neverExisted() was wrong before.
    assert_eq!(answer["earlierProblems"], 1);

    commit(root.path());
    assert_eq!(client.call_ok(TOOL, json!({}))["total"], 0);
    let branch = client.call_ok(TOOL, json!({"base": "HEAD~1"}));
    assert_eq!(problems(&branch), found);
}

#[test]
fn mcp_check_changes_tells_new_problems_of_a_file_from_earlier_ones() {
    let root = project();
    let mut client = McpClient::connect(root.path());
    let source = CALLERS.replace(
        "        $mailer->neverExisted();\n",
        "        $mailer->send();\n        $mailer->neverExisted();\n        $mailer->alsoMissing();\n        $mailer->neverExisted();\n",
    );
    write(&path(root.path(), "src/Newsletter.php"), &source);
    let answer = client.call_ok(TOOL, json!({}));
    let lines: Vec<&Value> = answer["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|problem| &problem["line"])
        .collect();
    assert_eq!(lines, [11, 12], "{answer}");
    assert_eq!(answer["earlierProblems"], 1);

    let first = client.call_ok(TOOL, json!({"maxResults": 1}));
    assert_eq!(first["problems"].as_array().unwrap().len(), 1);
    assert_eq!(first["total"], 2);
    assert_eq!(first["truncated"], true);
}

#[test]
fn mcp_check_changes_follows_moved_and_deleted_files() {
    let root = project();
    let mut client = McpClient::connect(root.path());
    // Moved without git, and an earlier problem moves along.
    std::fs::remove_file(path(root.path(), "src/Newsletter.php")).unwrap();
    write(
        &path(root.path(), "src/Letter.php"),
        &CALLERS.replace("Newsletter", "Letter"),
    );
    let answer = client.call_ok(TOOL, json!({}));
    assert_eq!(
        answer["changedFiles"],
        json!([{"path": "src/Letter.php", "change": "renamed"}])
    );
    assert_eq!(answer["total"], 0, "{answer}");
    assert_eq!(answer["earlierProblems"], 1);

    std::fs::remove_file(path(root.path(), "src/Mailer.php")).unwrap();
    let answer = client.call_ok(TOOL, json!({}));
    assert_eq!(
        answer["changedFiles"],
        json!([
            {"path": "src/Letter.php", "change": "renamed"},
            {"path": "src/Mailer.php", "change": "deleted"},
        ])
    );
    let found = problems(&answer);
    assert_eq!(found.len(), 1, "{answer}");
    assert!(found[0].1.contains("Mailer"));
}

#[test]
fn mcp_check_changes_includes_plugins_with_their_own_repository() {
    let root = project();
    write(&path(root.path(), ".gitignore"), "/custom/plugins\n");
    commit(root.path());
    let plugin = root.path().join("custom/plugins/Shop");
    write(
        &path(&plugin, "composer.json"),
        r#"{"autoload":{"psr-4":{"Shop\\":"src/"}}}"#,
    );
    git(&plugin, &["init", "--quiet"]);
    write(
        &path(&plugin, "src/Order.php"),
        "<?php\nnamespace Shop;\n\nclass Order\n{\n    public function run(): Missing\n    {\n    }\n}\n",
    );
    let mut client = McpClient::connect(root.path());
    // Neither repository has to have commits.
    let answer = client.call_ok(TOOL, json!({}));
    let order = "custom/plugins/Shop/src/Order.php";
    assert!(
        problems(&answer)
            .iter()
            .any(|(path, message)| path == order && message.contains("Missing")),
        "{answer}"
    );
    let below = client.call_ok(TOOL, json!({"path": "custom/plugins/Shop"}));
    assert_eq!(problems(&below), problems(&answer));
    let elsewhere = client.call_ok(TOOL, json!({"path": "src"}));
    assert_eq!(elsewhere["changedFiles"], json!([]));
}

#[test]
fn mcp_check_changes_explains_what_it_cannot_compare() {
    let root = project();
    let mut client = McpClient::connect(root.path());
    let error = |client: &mut McpClient, arguments: Value| {
        let result = client.call_tool(TOOL, arguments);
        assert!(result.is_error, "{:?}", result.text);
        result.text
    };
    let unknown = error(&mut client, json!({"base": "nowhere"}));
    assert!(unknown.contains("nowhere is not a revision"), "{unknown}");
    // Not an option of git.
    let option = error(&mut client, json!({"base": "--output=x"}));
    assert!(option.contains("is not a revision"), "{option}");
    let outside = error(&mut client, json!({"path": "../.."}));
    assert!(outside.contains("outside workspace root"), "{outside}");
}
