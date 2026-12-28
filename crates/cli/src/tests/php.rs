//! PHP refactor commands and quick fixes.

use serde_json::json;

use super::common::{McpClient, action_titles, path, run, temp_dir, write};

#[test]
fn check_useless_variable_respects_configuration_and_fixes_only_the_selected_rule() {
    let root = temp_dir();
    let file = path(root.path(), "Live.php");
    let source = "<?php\nuse Vendor\\Unused;\nfunction run() { $a = true; return $a; }\n";
    write(&file, source);
    let config = path(root.path(), ".config/shopware-lsp.yaml");
    let check = || {
        run(&[
            "--root",
            root.path().to_str().unwrap(),
            "check",
            "--only",
            "php.uselessVariable",
            "--fix",
            &file,
        ])
    };
    write(
        &config,
        r#"{"version":1,"diagnostics":{"rules":{"php.uselessVariable":"off"}}}"#,
    );
    let off = check();
    assert!(off.result.is_ok(), "{}", off.err);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), source);

    write(
        &config,
        r#"{"version":1,"diagnostics":{"rules":{"php.uselessVariable":"warning"}}}"#,
    );
    let fixed = check();
    assert!(fixed.result.is_ok(), "{}", fixed.err);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "<?php\nuse Vendor\\Unused;\nfunction run() { return true; }\n"
    );
}

#[test]
fn mcp_php_extract_method_uses_production_edits() {
    let root = temp_dir();
    let file = path(root.path(), "Live.php");
    let source = "<?php\nclass Demo { public function run($a) {\nreturn $a;\n} }\n";
    write(&file, source);
    let mut client = McpClient::connect(root.path());
    let mut args = json!({"path": "Live.php", "line": 3, "column": 1, "kind": "refactor.extract"});
    let listed = client.call_ok("shopware_code_actions", args.clone());
    let title = "Extract method 'extractedMethod'";
    assert!(
        action_titles(&listed).contains(&title.to_owned()),
        "{listed}"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), source);
    args["title"] = json!(title);
    client.call_ok("shopware_apply_code_action", args);
    let after = std::fs::read_to_string(&file).unwrap();
    assert!(
        after.contains("return $this->extractedMethod($a);"),
        "{after}"
    );
    assert!(
        after.contains("private function extractedMethod($a)"),
        "{after}"
    );
}

#[test]
fn mcp_php_extract_variable_uses_production_edits() {
    let root = temp_dir();
    let file = path(root.path(), "Live.php");
    let source = "<?php\nreturn build();\n";
    write(&file, source);
    let mut client = McpClient::connect(root.path());
    let mut args = json!({"path": "Live.php", "line": 2, "column": 9, "kind": "refactor.extract"});
    let listed = client.call_ok("shopware_code_actions", args.clone());
    let title = "Extract variable '$extracted'";
    assert!(
        action_titles(&listed).contains(&title.to_owned()),
        "{listed}"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), source);
    args["title"] = json!(title);
    client.call_ok("shopware_apply_code_action", args);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "<?php\n$extracted = build();\nreturn $extracted;\n"
    );
}

#[test]
fn mcp_php_import_cleanup_uses_production_analysis_and_edits() {
    for kind in ["quickfix", "source.organizeImports"] {
        let root = temp_dir();
        let file = path(root.path(), "Live.php");
        let source = "<?php\nuse Vendor\\Unused;\nclass Live {}\n";
        write(&file, source);
        let mut client = McpClient::connect(root.path());
        let diagnostics = client.call_ok(
            "shopware_diagnostics",
            json!({"path": "Live.php", "severity": "hint"}),
        );
        let items = diagnostics["diagnostics"].as_array().unwrap();
        assert_eq!(items.len(), 1, "{diagnostics}");
        assert_eq!(items[0]["code"], "php.unusedImport");
        assert_eq!(items[0]["range"]["start"]["line"], 2);
        let mut args = json!({"path": "Live.php", "line": 2, "column": 5, "kind": kind});
        let listed = client.call_ok("shopware_code_actions", args.clone());
        let title = if kind == "quickfix" {
            "Remove unused import 'Unused'"
        } else {
            "Organize Imports"
        };
        assert!(
            action_titles(&listed).contains(&title.to_owned()),
            "{kind}: {listed}"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), source);
        args["title"] = json!(title);
        client.call_ok("shopware_apply_code_action", args);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "<?php\nclass Live {}\n"
        );
    }
}

#[test]
fn check_and_mcp_use_the_shared_removal_for_redundant_overrides() {
    let root = temp_dir();
    let file = path(root.path(), "Child.php");
    write(
        &path(root.path(), "Base.php"),
        "<?php class Base { function hook(): void {} function count(): int { return 1; } }",
    );
    let source = "<?php\nclass Child extends Base {\n    function hook(): void {}\n    function count(): int { return parent::count(); }\n    function keep(): int { return 2; }\n}\n";
    write(&file, source);
    let check = || {
        run(&[
            "--root",
            root.path().to_str().unwrap(),
            "check",
            "--only",
            "php.redundantOverride",
            "--fix",
            &file,
        ])
    };
    let config = path(root.path(), ".config/shopware-lsp.yaml");
    write(
        &config,
        r#"{"version":1,"diagnostics":{"rules":{"php.redundantOverride":"off"}}}"#,
    );
    let off = check();
    assert!(off.result.is_ok(), "{}", off.err);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), source);
    write(&config, r#"{"version":1}"#);

    {
        let mut client = McpClient::connect(root.path());
        let mut args = json!({"path":"Child.php", "line":4, "column":14, "kind":"quickfix"});
        let listed = client.call_ok("shopware_code_actions", args.clone());
        let title = "Remove redundant override";
        assert!(
            action_titles(&listed).contains(&title.to_owned()),
            "{listed}"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), source);
        args["title"] = json!(title);
        client.call_ok("shopware_apply_code_action", args);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            source.replace(
                "    function count(): int { return parent::count(); }\n",
                ""
            )
        );
    }

    let fixed = check();
    assert!(fixed.result.is_ok(), "{}", fixed.err);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "<?php\nclass Child extends Base {\n    function keep(): int { return 2; }\n}\n"
    );
}

#[test]
fn check_php_version_uses_the_minimum_of_each_package() {
    let root = temp_dir();
    let directory = root.path();
    write(
        &path(directory, "composer.json"),
        r#"{"require":{"php":"^8.4","shopware/core":"^6.7"}}"#,
    );
    write(
        &path(directory, "custom/plugins/Old/composer.json"),
        r#"{"require":{"shopware/core":"~6.7.0 || ~6.5.0"}}"#,
    );
    write(
        &path(directory, "custom/plugins/New/composer.json"),
        r#"{"require":{"php":"^8.4 || ^8.2","shopware/core":"~6.5.0"}}"#,
    );
    write(
        &path(directory, "custom/plugins/Platform/composer.json"),
        r#"{"require":{"shopware/core":"6.7.17.1"},"config":{"platform":{"php":"8.5"}}}"#,
    );
    for relative in [
        "Root.php",
        "custom/plugins/Old/src/Old.php",
        "custom/plugins/New/src/New.php",
        "custom/plugins/Platform/src/Platform.php",
    ] {
        write(
            &path(directory, relative),
            "<?php readonly class Example { public const string KEY = 'k'; }",
        );
    }
    let root_path = directory.to_str().unwrap();
    let output = run(&[
        "--root",
        root_path,
        "--json",
        "check",
        "--only",
        "php.version",
        root_path,
    ]);
    assert!(
        output.result.is_ok(),
        "{:?} {} {}",
        output.result,
        output.err,
        output.out
    );
    let findings: Vec<serde_json::Value> = serde_json::from_str(&output.out).unwrap();
    assert_eq!(findings.len(), 3, "{}", output.out);
    for (package, version, count) in [("Old.php", "8.1", 2), ("New.php", "8.2", 1)] {
        let package_findings: Vec<_> = findings
            .iter()
            .filter(|f| f["uri"].as_str().unwrap().ends_with(package))
            .collect();
        assert_eq!(package_findings.len(), count);
        for finding in package_findings {
            let diagnostic = &finding["diagnostic"];
            assert_eq!(diagnostic["severity"], 2, "{finding}");
            assert!(diagnostic["message"].as_str().unwrap().contains(version));
        }
    }
}

#[test]
fn implement_methods_requires_explicit_action_and_respects_configuration() {
    let root = temp_dir();
    let file = path(root.path(), "Child.php");
    let source = "<?php\nclass Child implements Contract {}\n";
    write(&file, source);
    write(
        &path(root.path(), "Contract.php"),
        "<?php interface Contract { function load(int $n = 42): void; }",
    );
    let config = path(root.path(), ".config/shopware-lsp.yaml");
    let mut args = json!({"path":"Child.php", "line":2, "column":7, "kind":"quickfix"});
    let title = "Implement missing methods";
    write(
        &config,
        r#"{"version":1,"diagnostics":{"rules":{"php.abstract":"off"}}}"#,
    );
    {
        let mut client = McpClient::connect(root.path());
        let listed = client.call_ok("shopware_code_actions", args.clone());
        assert!(
            !action_titles(&listed).contains(&title.to_owned()),
            "{listed}"
        );
    }
    write(&config, r#"{"version":1}"#);
    let check = run(&[
        "--root",
        root.path().to_str().unwrap(),
        "check",
        "--only",
        "php.abstract",
        "--fix",
        &file,
    ]);
    assert!(
        check.out.contains("[php.abstract]"),
        "{} {}",
        check.out,
        check.err
    );
    assert!(!check.out.contains("[fixable]"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), source);
    let mut client = McpClient::connect(root.path());
    let listed = client.call_ok("shopware_code_actions", args.clone());
    assert!(
        action_titles(&listed).contains(&title.to_owned()),
        "{listed}"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), source);
    args["title"] = json!(title);
    client.call_ok("shopware_apply_code_action", args);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "<?php\nclass Child implements Contract {\n    public function load(int $n = 42): void\n    {\n        throw new LogicException('Not implemented.');\n    }\n}\n"
    );
}

#[test]
fn match_fixes_require_explicit_action_and_follow_configuration() {
    let root = temp_dir();
    let file = path(root.path(), "Match.php");
    let config = path(root.path(), ".config/shopware-lsp.yaml");
    let source = "<?php\nenum Status { case A; case B; }\nfunction run(Status $s) {\n    return match ($s) {\n        Status::A => 1,\n        Status::A => 2,\n    };\n}";
    write(&file, source);
    let check = || {
        run(&[
            "--root",
            root.path().to_str().unwrap(),
            "check",
            "--only",
            "php.matchMissing,php.matchDuplicate",
            "--fix",
            &file,
        ])
    };
    write(
        &config,
        r#"{"version":1,"diagnostics":{"rules":{"php.matchMissing":"off","php.matchDuplicate":"off"}}}"#,
    );
    let off = check();
    assert!(off.result.is_ok(), "{}", off.err);
    assert!(!off.out.contains("[php.match"), "{}", off.out);
    write(&config, r#"{"version":1}"#);
    let enabled = check();
    assert!(
        enabled.out.contains("[php.matchMissing]") && enabled.out.contains("[php.matchDuplicate]"),
        "{} {}",
        enabled.out,
        enabled.err
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), source);
    let mut client = McpClient::connect(root.path());
    for (line, column, title) in [
        (6, 10, "Remove duplicate match arm"),
        (4, 19, "Add missing match arms"),
    ] {
        let mut args = json!({"path":"Match.php","line":line,"column":column,"kind":"quickfix"});
        let listed = client.call_ok("shopware_code_actions", args.clone());
        assert!(
            action_titles(&listed).contains(&title.to_owned()),
            "{listed}"
        );
        args["title"] = json!(title);
        client.call_ok("shopware_apply_code_action", args);
    }
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        source.replace(
            "Status::A => 2,",
            r"\Status::B => throw new \UnhandledMatchError(),"
        )
    );
}

#[test]
fn move_class_previews_then_writes_the_same_psr4_move() {
    let root = temp_dir();
    write(
        &path(root.path(), ".config/shopware-lsp.yaml"),
        "version: 1\n",
    );
    let old = path(root.path(), "src/Old.php");
    let new = path(root.path(), "src/Model/NewItem.php");
    let caller = path(root.path(), "src/Consumer.php");
    write(
        &path(root.path(), "composer.json"),
        r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#,
    );
    let source = r"<?php namespace App; class Old {}";
    let usage = r"<?php namespace Client; use App\Old; new Old();";
    write(&old, source);
    write(&caller, usage);
    let invoke = |flag: &str| {
        run(&[
            "--root",
            root.path().to_str().unwrap(),
            "lsp",
            "move-class",
            flag,
            &old,
            &new,
        ])
    };
    let preview = invoke("-d");
    assert!(
        preview.result.is_ok(),
        "{:?} {}",
        preview.result,
        preview.err
    );
    assert!(preview.out.contains("class NewItem"), "{}", preview.out);
    assert_eq!(std::fs::read_to_string(&old).unwrap(), source);
    assert_eq!(std::fs::read_to_string(&caller).unwrap(), usage);
    assert!(!std::path::Path::new(&new).exists());
    let applied = invoke("-w");
    assert!(
        applied.result.is_ok(),
        "{:?} {}",
        applied.result,
        applied.err
    );
    assert_eq!(
        std::fs::read_to_string(&new).unwrap(),
        r"<?php namespace App\Model; class NewItem {}"
    );
    assert_eq!(
        std::fs::read_to_string(&caller).unwrap(),
        r"<?php namespace Client; use App\Model\NewItem as Old; new Old();"
    );
    assert!(!std::path::Path::new(&old).exists());
}

#[test]
fn phpunit_navigation_create_test_previews_and_writes_in_nearest_package() {
    let root = temp_dir();
    write(
        &path(root.path(), ".config/shopware-lsp.yaml"),
        "version: 1\n",
    );
    write(
        &path(root.path(), "composer.json"),
        r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#,
    );
    let plugin = root.path().join("custom/plugins/Example");
    write(
        &path(&plugin, "composer.json"),
        r#"{"autoload":{"psr-4":{"Example\\":"src/"}},"autoload-dev":{"psr-4":{"Example\\Tests\\":"tests/"}}}"#,
    );
    let class = path(&plugin, "src/Cart.php");
    let test = path(&plugin, "tests/CartTest.php");
    write(&class, "<?php namespace Example;\nclass Cart {}");
    let invoke = |mode: &str| {
        run(&[
            "--root",
            root.path().to_str().unwrap(),
            "lsp",
            "codeaction",
            "--kind",
            "refactor.rewrite",
            "--exec",
            "--title",
            "^Create PHPUnit test 'CartTest'$",
            mode,
            &format!("{class}:2:8"),
        ])
    };
    let preview = invoke("-d");
    assert!(
        preview.result.is_ok(),
        "{:?} {}",
        preview.result,
        preview.err
    );
    assert!(
        preview.out.contains("class CartTest extends TestCase"),
        "{}",
        preview.out
    );
    assert!(!std::path::Path::new(&test).exists());
    let applied = invoke("-w");
    assert!(
        applied.result.is_ok(),
        "{:?} {}",
        applied.result,
        applied.err
    );
    let content = std::fs::read_to_string(&test).unwrap();
    assert!(content.contains("namespace Example\\Tests;"));
    assert!(content.contains("markTestIncomplete"));
    assert!(!content.contains("CoversClass"));
    assert!(invoke("-w").result.is_err());
    assert_eq!(std::fs::read_to_string(&test).unwrap(), content);
}
