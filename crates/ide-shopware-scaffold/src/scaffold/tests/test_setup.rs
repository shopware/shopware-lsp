use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{Value, json};
use swlsp_uriutil::file_uri;
use tempfile::TempDir;

use super::{ctx, path_string, raw, write};
use crate::scaffold::{Provider, Result, ShopwareRequest};

const COMPOSER: &str = r#"{
    "name": "acme/blog",
    "type": "shopware-platform-plugin",
    "require": {
        "shopware/core": "~6.6.0 || ~6.7.0"
    },
    "extra": {
        "shopware-plugin-class": "Acme\\Blog\\AcmeBlog"
    },
    "autoload": {
        "psr-4": {
            "Acme\\Blog\\": "src/"
        }
    }
}
"#;
const WORKFLOW: &str = ".github/workflows/ci.yml";

struct Shop {
    root: TempDir,
    plugin: PathBuf,
}

/// What the scaffold would leave in the plugin, and what it says.
struct Outcome {
    files: BTreeMap<String, String>,
    primary: String,
    notes: String,
}

impl Shop {
    fn new(directory: &str) -> Self {
        let root = TempDir::new().unwrap();
        let plugin = root.path().join(directory).join("AcmeBlog");
        std::fs::create_dir_all(plugin.join("src")).unwrap();
        Shop { root, plugin }
    }

    /// A plugin in its own repository.
    fn plugin(composer: &str) -> Self {
        let shop = Self::new("custom/plugins");
        write(shop.plugin.join("composer.json"), composer);
        std::fs::create_dir_all(shop.plugin.join(".git")).unwrap();
        shop
    }

    fn with(self, path: &str, content: &str) -> Self {
        write(self.plugin.join(path), content);
        self
    }

    fn create(&self, kind: &str, directory: &str, name: &str, options: Value) -> Result<Outcome> {
        let request = ShopwareRequest {
            kind: kind.to_owned(),
            directory_uri: file_uri(&path_string(self.root.path().join(directory))),
            name: name.to_owned(),
            options: options.as_object().cloned().unwrap_or_default(),
        };
        let response = Provider::new(&path_string(self.root.path()), None, None, None)
            .create_shopware(&ctx(), Some(&raw(&request)))?;
        let prefix = file_uri(&path_string(&self.plugin)) + "/";
        let relative = |uri: &str| uri.strip_prefix(&prefix).unwrap().to_owned();
        let mut files = BTreeMap::new();
        for change in response.edit.unwrap().document_changes {
            if change.kind == "create" {
                files.insert(relative(&change.uri), String::new());
                continue;
            }
            let path = relative(&change.text_document.unwrap().uri);
            let mut text = files.get(&path).cloned().unwrap_or_default();
            if text.is_empty() {
                text = std::fs::read_to_string(self.plugin.join(&path)).unwrap_or_default();
            }
            for edit in change.edits.iter().rev() {
                assert_eq!(edit.range.start, edit.range.end, "only inserts");
                let offset: usize = text
                    .split_inclusive('\n')
                    .take(edit.range.start.line as usize)
                    .map(str::len)
                    .sum();
                text.insert_str(offset + edit.range.start.character as usize, &edit.new_text);
            }
            files.insert(path, text);
        }
        Ok(Outcome {
            files,
            primary: relative(&response.primary_file_uri),
            notes: response.notes.join("\n"),
        })
    }

    fn setup(&self) -> Result<Outcome> {
        self.create(
            "test-setup",
            &path_string(self.plugin.strip_prefix(self.root.path()).unwrap()),
            "",
            Value::Null,
        )
    }
}

impl Outcome {
    fn paths(&self) -> Vec<&str> {
        self.files.keys().map(String::as_str).collect()
    }
}

#[test]
fn a_plugin_gets_phpunit_and_a_workflow() {
    let created = Shop::plugin(COMPOSER).setup().unwrap();
    assert_eq!(
        created.paths(),
        [
            WORKFLOW,
            "composer.json",
            "phpunit.xml.dist",
            "tests/TestBootstrap.php"
        ]
    );
    assert_eq!(created.primary, "phpunit.xml.dist");
    assert_eq!(created.notes, "");

    let phpunit = &created.files["phpunit.xml.dist"];
    assert!(phpunit.contains("<testsuite name=\"AcmeBlog\">"));
    assert!(phpunit.contains("<directory>src</directory>"));
    assert!(phpunit.contains("bootstrap=\"tests/TestBootstrap.php\""));

    let workflow = &created.files[WORKFLOW];
    assert!(workflow.contains("shopware: ['6.6', '6.7']"), "{workflow}");
    assert!(workflow.contains("extensionName: AcmeBlog"));
    assert!(workflow.contains("major: v${{ matrix.shopware }}."));
    assert!(!workflow.contains("{name}") && !workflow.contains("{versions}"));

    let expected = COMPOSER.replace(
        "        }\n    }\n}\n",
        r#"        }
    },
    "autoload-dev": {
        "psr-4": {
            "Acme\\Blog\\Tests\\": "tests/"
        }
    }
}
"#,
    );
    assert_eq!(created.files["composer.json"], expected);
}

#[test]
fn what_exists_is_kept() {
    // PHPUnit is configured, under any name it looks for.
    for name in ["phpunit.xml", "phpunit.xml.dist", "phpunit.dist.xml"] {
        let created = Shop::plugin(COMPOSER).with(name, "").setup().unwrap();
        assert_eq!(created.paths(), [WORKFLOW]);
        assert!(created.notes.contains(&format!("{name} exists")));
    }

    // A bootstrap without a configuration is used.
    let created = Shop::plugin(COMPOSER)
        .with("tests/TestBootstrap.php", "<?php")
        .setup()
        .unwrap();
    assert_eq!(
        created.paths(),
        [WORKFLOW, "composer.json", "phpunit.xml.dist"]
    );

    // The tests are mapped.
    let mapped = COMPOSER.replace(
        "\"autoload\"",
        r#""autoload-dev": {"psr-4": {"Acme\\Blog\\Test\\": "tests/"}}, "autoload""#,
    );
    let created = Shop::plugin(&mapped).setup().unwrap();
    assert!(!created.files.contains_key("composer.json"));

    // An `autoload-dev` without a mapping is not guessed at.
    let other = COMPOSER.replace(
        "\"autoload\"",
        r#""autoload-dev": {"files": []}, "autoload""#,
    );
    let created = Shop::plugin(&other).setup().unwrap();
    assert!(!created.files.contains_key("composer.json"));
    assert!(created.notes.contains("Map Acme\\Blog\\Tests\\ to tests/"));
}

#[test]
fn a_plugin_that_is_checked_gets_no_second_workflow() {
    for (path, content, reason) in [
        (WORKFLOW, "name: Mine\n", "ci.yml exists"),
        (
            ".github/workflows/style.yml",
            "uses: shopware/github-actions/extension-verifier@main\n",
            "style.yml checks the plugin already",
        ),
        (
            ".github/workflows/lint.yaml",
            "run: shopware-cli extension validate .\n",
            "lint.yaml checks the plugin already",
        ),
        (".gitlab-ci.yml", "", "the plugin uses .gitlab-ci.yml"),
    ] {
        let shop = Shop::plugin(COMPOSER).with(path, content);
        let created = shop.setup().unwrap();
        assert!(!created.files.contains_key(WORKFLOW), "{path}");
        assert!(created.notes.contains(reason), "{}", created.notes);

        // Nothing is left to add.
        let error = shop.with("phpunit.xml", "").setup().err().unwrap();
        assert!(
            error
                .to_string()
                .contains("AcmeBlog already has this setup"),
            "{error}"
        );
    }

    // A workflow for something else does not count.
    let created = Shop::plugin(COMPOSER)
        .with(".github/workflows/release.yml", "name: Release\n")
        .setup()
        .unwrap();
    assert!(created.files.contains_key(WORKFLOW));
}

#[test]
fn the_workflow_does_not_repeat_or_break_phpunit() {
    let created = Shop::plugin(COMPOSER)
        .with(".github/workflows/test.yml", "run: vendor/bin/phpunit\n")
        .setup()
        .unwrap();
    assert!(!created.files[WORKFLOW].contains("phpunit"));
    assert!(created.files[WORKFLOW].contains("check-against: [lowest, highest]"));
    assert!(created.notes.contains("test.yml does already"));

    for path in ["config/phpunit.xml", "dev-ops/phpunit/phpunit.xml.dist"] {
        let created = Shop::plugin(COMPOSER).with(path, "").setup().unwrap();
        assert_eq!(created.paths(), [WORKFLOW]);
        assert!(!created.files[WORKFLOW].contains("phpunit"));
        assert!(created.notes.contains(&format!("{path} exists")));
    }

    // The configuration of a dependency is not the one of the plugin.
    let created = Shop::plugin(COMPOSER)
        .with("vendor/acme/phpunit.xml", "")
        .setup()
        .unwrap();
    assert!(created.files.contains_key("phpunit.xml.dist"));
}

#[test]
fn the_workflow_goes_where_github_reads_it() {
    let shop = Shop::new("custom/static-plugins");
    write(shop.plugin.join("composer.json"), COMPOSER);
    let created = shop.setup().unwrap();
    assert!(!created.files.contains_key(WORKFLOW));
    assert!(created.notes.contains("part of the repository of the shop"));

    let shop = Shop::new("custom/plugins");
    write(shop.plugin.join("composer.json"), COMPOSER);
    let created = shop.setup().unwrap();
    assert!(created.files.contains_key(WORKFLOW));
    assert!(created.notes.contains("the root of its repository"));
}

#[test]
fn phpunit_runs_on_the_supported_versions() {
    let versions = |composer: &str| {
        let created = Shop::plugin(composer).setup().unwrap();
        let workflow = created.files[WORKFLOW].clone();
        let line = workflow
            .lines()
            .find(|line| line.trim_start().starts_with("shopware: ["))
            .unwrap();
        (line.trim().to_owned(), created.notes)
    };
    let constraint = |value: &str| COMPOSER.replace("~6.6.0 || ~6.7.0", value);
    assert_eq!(
        versions(&constraint(">=6.5.8.0 <6.8")).0,
        "shopware: ['6.5', '6.6', '6.7']"
    );
    assert_eq!(versions(&constraint("~6.7")).0, "shopware: ['6.7']");
    assert_eq!(
        versions(&COMPOSER.replace("shopware/core", "shopware/storefront")).0,
        "shopware: ['6.6', '6.7']"
    );
    for unknown in [
        constraint("dev-trunk"),
        COMPOSER.replace("shopware/core", "acme/other"),
    ] {
        let (line, notes) = versions(&unknown);
        assert_eq!(line, "shopware: ['6.7']");
        assert!(notes.contains("runs PHPUnit on 6.7 only"), "{notes}");
    }
}

#[test]
fn only_a_plugin_can_be_set_up() {
    let shop = Shop::new("custom/plugins");
    assert!(shop.setup().is_err());
    write(
        shop.plugin.join("composer.json"),
        &COMPOSER.replace("shopware-plugin-class", "other"),
    );
    let error = shop.setup().err().unwrap();
    assert!(error.to_string().contains("shopware-plugin-class"));
}

#[test]
fn a_new_plugin_has_the_setup_unless_it_is_left_out() {
    let shop = || {
        let shop = Shop::new("custom/plugins");
        std::fs::remove_dir_all(&shop.plugin).unwrap();
        write(
            shop.root.path().join("composer.json"),
            r#"{"require": {"shopware/core": "~6.7.0"}}"#,
        );
        shop
    };
    let create = |options| {
        shop()
            .create("plugin", "custom/plugins", "AcmeBlog", options)
            .unwrap()
    };
    let created = create(json!({"namespace": "Acme\\Blog"}));
    assert_eq!(
        created.paths(),
        [
            WORKFLOW,
            "composer.json",
            "phpunit.xml.dist",
            "src/AcmeBlog.php",
            "src/Resources/config/services.yaml",
            "tests/TestBootstrap.php",
        ]
    );
    assert_eq!(created.primary, "src/AcmeBlog.php");
    assert!(created.files[WORKFLOW].contains("shopware: ['6.7']"));
    let composer: Value = serde_json::from_str(&created.files["composer.json"]).unwrap();
    assert_eq!(
        composer["autoload-dev"]["psr-4"],
        json!({"Acme\\Blog\\Tests\\": "tests/"})
    );

    for value in [json!(false), json!("false")] {
        let created = create(json!({"namespace": "Acme\\Blog", "testSetup": value}));
        assert_eq!(
            created.paths(),
            [
                "composer.json",
                "src/AcmeBlog.php",
                "src/Resources/config/services.yaml"
            ]
        );
        assert!(!created.files["composer.json"].contains("autoload-dev"));
    }

    // Both kinds write the same setup.
    let shop = shop();
    let created = create(json!({"namespace": "Acme\\Blog"}));
    for path in ["composer.json", "src/AcmeBlog.php"] {
        write(shop.plugin.join(path), &created.files[path]);
    }
    for (path, content) in shop.setup().unwrap().files {
        assert_eq!(content, created.files[&path], "{path}");
    }
}
