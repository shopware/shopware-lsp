//! PHPUnit and CI of a plugin.
//!
//! The linters need no configuration: shopware-cli, which the workflow runs,
//! brings its own and would replace it with a file of the plugin.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;
use swlsp_php_project::{Version, constraint_allows};
use swlsp_rewrite::{Builder, DocumentPlan};
use swlsp_shopware_entityschema::{canonical_json, find_plugin_context};
use swlsp_uriutil::file_uri;

use crate::scaffold::shopware::{GeneratedFile, Scaffold, generated};
use crate::scaffold::{Provider, Result, errorf, paths};

pub(super) const TEST_SETUP: &str = "test-setup";
/// Where the tests go, as Composer writes it.
pub(super) const DIRECTORY: &str = "tests/";

/// shopware-cli leaves this name out of the ZIP, but not `phpunit.xml`.
const CONFIGURATION: &str = "phpunit.xml.dist";
/// Where PHPUnit looks for its configuration.
const CONFIGURATIONS: [&str; 3] = ["phpunit.xml", CONFIGURATION, "phpunit.dist.xml"];
const BOOTSTRAP: &str = "tests/TestBootstrap.php";
const WORKFLOWS: &str = ".github/workflows";
const WORKFLOW: &str = "ci.yml";
/// What configures another CI than GitHub Actions.
const OTHER_CI: [&str; 2] = [".gitlab-ci.yml", "bitbucket-pipelines.yml"];
/// What a workflow that checks an extension contains.
const EXTENSION_CHECKS: [&str; 2] = ["extension-verifier", "extension validate"];

/// Holds no configuration of the plugin itself.
const FOREIGN_DIRECTORIES: [&str; 4] = ["node_modules", "src", "var", "vendor"];

/// The minor versions of Shopware 6 the shared actions can test on their
/// default PHP version.
const SHOPWARE_MINORS: [i64; 3] = [5, 6, 7];

const PACKAGES: [&str; 4] = [
    "shopware/core",
    "shopware/platform",
    "shopware/administration",
    "shopware/storefront",
];

/// The namespace of the tests of a plugin, as Composer writes it.
pub(super) fn namespace(plugin: &str) -> String {
    format!("{plugin}\\Tests\\")
}

pub(super) struct Plugin {
    pub(super) root: String,
    /// The name of the plugin class, which Shopware knows the plugin by.
    pub(super) name: String,
    /// The PHP sources, relative to the root.
    pub(super) source: String,
    /// The Shopware versions the plugin supports.
    pub(super) constraint: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Composer {
    require: BTreeMap<String, Value>,
    #[serde(rename = "autoload-dev")]
    autoload_dev: Option<Value>,
}

impl Provider {
    /// Adds what `directory`'s plugin lacks.
    pub(super) fn test_setup(&self, directory: &str) -> Result<Scaffold> {
        let context = find_plugin_context(&self.root, directory)?;
        let name = context.plugin_class.rsplit('\\').next().unwrap_or_default();
        if name.is_empty() {
            return Err(errorf!(
                "the composer.json of the plugin has no extra.shopware-plugin-class"
            ));
        }
        let composer_path = paths::join(&[&context.root, "composer.json"]);
        let source = paths::read_file(&composer_path)?.unwrap_or_default();
        let composer: Composer = canonical_json::from_slice(source.as_bytes())
            .map_err(|error| errorf!("parse plugin composer.json: {error}"))?;
        let plugin = Plugin {
            source: paths::rel(&context.root, &context.source_root)
                .map(|path| paths::to_slash(&path))
                .map_err(|error| errorf!("{error}"))?,
            constraint: PACKAGES
                .iter()
                .find_map(|package| composer.require.get(*package)?.as_str())
                .map(str::to_owned),
            name: name.to_owned(),
            root: context.root,
        };

        let mut scaffold = Scaffold::default();
        let configured = plugin.phpunit_configuration();
        if let Some(existing) = &configured {
            scaffold
                .notes
                .push(format!("PHPUnit was left as it is: {existing} exists."));
        } else {
            for file in plugin.test_files() {
                if plugin.exists(BOOTSTRAP) && file.path == plugin.path(BOOTSTRAP) {
                    scaffold
                        .notes
                        .push(format!("{BOOTSTRAP} exists and is used as it is."));
                } else {
                    scaffold.files.push(file);
                }
            }
            match composer.autoload_dev {
                None => scaffold.documents.push(autoload_plan(
                    &composer_path,
                    source,
                    &namespace(&context.base_namespace),
                )?),
                Some(value) if value.get("psr-4").is_none() => scaffold.notes.push(format!(
                    "Map {} to {DIRECTORY} in \"autoload-dev\" of the composer.json.",
                    namespace(&context.base_namespace)
                )),
                Some(_) => {}
            }
        }
        // The shared action looks for the configuration in the root.
        let at_root = configured.is_none_or(|path| !path.contains('/'));
        scaffold
            .files
            .extend(plugin.workflow(at_root, &mut scaffold.notes));
        let Some(first) = scaffold.files.first() else {
            return Err(errorf!(
                "{} already has this setup. {}",
                plugin.name,
                scaffold.notes.join(" ")
            ));
        };
        scaffold.primary = first.path.clone();
        Ok(scaffold)
    }
}

impl Plugin {
    fn path(&self, relative: &str) -> String {
        paths::join(&[&self.root, relative])
    }

    /// Whether something is there, or cannot be ruled out.
    fn exists(&self, relative: &str) -> bool {
        !matches!(paths::stat(&self.path(relative)), paths::Stat::Missing)
    }

    fn first_existing<'a>(&self, candidates: &[&'a str]) -> Option<&'a str> {
        candidates.iter().copied().find(|path| self.exists(path))
    }

    /// The configuration PHPUnit has: in the root, or up to two directories
    /// below it, as in `config/phpunit.xml`.
    fn phpunit_configuration(&self) -> Option<String> {
        if let Some(existing) = self.first_existing(&CONFIGURATIONS) {
            return Some(existing.to_owned());
        }
        let mut directories = self.directories("");
        let nested: Vec<String> = directories
            .iter()
            .flat_map(|directory| self.directories(directory))
            .collect();
        directories.extend(nested);
        directories.iter().find_map(|directory| {
            CONFIGURATIONS
                .iter()
                .map(|name| format!("{directory}/{name}"))
                .find(|path| self.exists(path))
        })
    }

    /// The directories in `relative`, without hidden and foreign ones.
    fn directories(&self, relative: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.path(relative))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with('.') && !FOREIGN_DIRECTORIES.contains(&name.as_str()))
            .map(|name| match relative {
                "" => name,
                _ => format!("{relative}/{name}"),
            })
            .collect();
        names.sort();
        names
    }

    /// The configuration of PHPUnit and the file that starts Shopware for it.
    pub(super) fn test_files(&self) -> [GeneratedFile; 2] {
        [
            generated(
                self.path(CONFIGURATION),
                PHPUNIT_XML
                    .replace("{name}", &self.name)
                    .replace("{source}", &self.source),
            ),
            generated(self.path(BOOTSTRAP), TEST_BOOTSTRAP_PHP),
        ]
    }

    /// The GitHub workflow, unless the plugin is checked already or GitHub
    /// would not run it. It runs PHPUnit when `phpunit` is set and no other
    /// workflow does.
    pub(super) fn workflow(&self, phpunit: bool, notes: &mut Vec<String>) -> Option<GeneratedFile> {
        if let Some(reason) = self.no_workflow() {
            notes.push(format!("No GitHub workflow was added: {reason}."));
            return None;
        }
        if !self.exists(".git") {
            notes.push(format!(
                "GitHub runs {WORKFLOWS}/{WORKFLOW} only when the plugin is the root of its repository."
            ));
        }
        let mut content = WORKFLOW_YAML.to_owned();
        if let Some(existing) = self.workflow_with(&["phpunit"]) {
            notes.push(format!(
                "{WORKFLOWS}/{WORKFLOW} does not run PHPUnit: {existing} does already."
            ));
        } else if !phpunit {
            notes.push(format!(
                "{WORKFLOWS}/{WORKFLOW} does not run PHPUnit: its configuration is not in the root of the plugin."
            ));
        } else {
            let versions = self.shopware_versions(notes);
            content.push_str(
                &WORKFLOW_PHPUNIT_YAML
                    .replace("{name}", &self.name)
                    .replace("{versions}", &versions.join(", ")),
            );
        }
        Some(generated(
            self.path(&format!("{WORKFLOWS}/{WORKFLOW}")),
            content,
        ))
    }

    fn no_workflow(&self) -> Option<String> {
        if let Some(existing) = self.first_existing(&OTHER_CI) {
            return Some(format!("the plugin uses {existing}"));
        }
        let path = format!("{WORKFLOWS}/{WORKFLOW}");
        if self.exists(&path) {
            return Some(format!("{path} exists"));
        }
        if let Some(existing) = self.workflow_with(&EXTENSION_CHECKS) {
            return Some(format!("{existing} checks the plugin already"));
        }
        let parent = paths::base(&paths::dir(&self.root));
        (parent == "static-plugins" && !self.exists(".git")).then(|| {
            "a plugin in static-plugins is part of the repository of the shop, and GitHub reads only the workflows at its root".to_owned()
        })
    }

    /// The first workflow that contains one of `needles`.
    fn workflow_with(&self, needles: &[&str]) -> Option<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.path(WORKFLOWS))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".yml") || name.ends_with(".yaml"))
            .collect();
        names.sort();
        names
            .into_iter()
            .map(|name| format!("{WORKFLOWS}/{name}"))
            .find(|path| {
                let content = paths::read_file(&self.path(path)).ok().flatten();
                content.is_some_and(|content| needles.iter().any(|needle| content.contains(needle)))
            })
    }

    /// The minor versions to run PHPUnit on, quoted for YAML.
    fn shopware_versions(&self, notes: &mut Vec<String>) -> Vec<String> {
        let supported: Vec<i64> = SHOPWARE_MINORS
            .into_iter()
            .filter(|minor| {
                self.constraint.as_deref().is_some_and(|constraint| {
                    constraint_allows(
                        constraint,
                        Version::new(6, *minor, 0),
                        Version::new(6, minor + 1, 0),
                    ) == Some(true)
                })
            })
            .collect();
        let quoted = |minor: &i64| format!("'6.{minor}'");
        if supported.is_empty() {
            let latest = SHOPWARE_MINORS.iter().max().map(quoted);
            notes.push(format!(
                "The composer.json does not tell which Shopware versions to test, so {WORKFLOWS}/{WORKFLOW} runs PHPUnit on {} only.",
                latest.as_deref().unwrap_or_default().trim_matches('\'')
            ));
            return latest.into_iter().collect();
        }
        supported.iter().map(quoted).collect()
    }
}

/// Maps the namespace of the tests at the end of a composer.json that has no
/// `autoload-dev`.
fn autoload_plan(path: &str, source: String, namespace: &str) -> Result<DocumentPlan> {
    let body = source.trim_end().strip_suffix('}').map(str::trim_end);
    let Some(body) = body.filter(|body| !body.ends_with('{')) else {
        return Err(errorf!("{path} is not a JSON object"));
    };
    // The members of the file are indented as the first one is.
    let indent: String = source
        .lines()
        .skip(1)
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default()
        .chars()
        .take_while(|character| character.is_whitespace())
        .collect();
    let end = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let key = Value::from(namespace);
    let member = format!(
        ",{end}{indent}\"autoload-dev\": {{{end}{indent}{indent}\"psr-4\": {{{end}{indent}{indent}{indent}{key}: \"{DIRECTORY}\"{end}{indent}{indent}}}{end}{indent}}}"
    );
    let mut builder = Builder::new(&source);
    builder.insert(body.len() as u32, member)?;
    let edits = builder.finish()?;
    Ok(DocumentPlan::new(file_uri(path), None, source, edits))
}

/// The order is random, so a result cache would only leave a file behind.
const PHPUNIT_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<phpunit xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
         xsi:noNamespaceSchemaLocation="https://schema.phpunit.de/10.5/phpunit.xsd"
         bootstrap="tests/TestBootstrap.php"
         cacheResult="false"
         colors="true"
         executionOrder="random">
    <source>
        <include>
            <directory>{source}</directory>
        </include>
    </source>
    <php>
        <ini name="error_reporting" value="-1"/>
        <server name="KERNEL_CLASS" value="Shopware\Core\Kernel"/>
        <env name="APP_ENV" value="test"/>
        <env name="APP_DEBUG" value="1"/>
        <env name="SYMFONY_DEPRECATIONS_HELPER" value="weak"/>
    </php>
    <testsuites>
        <testsuite name="{name}">
            <directory>tests</directory>
        </testsuite>
    </testsuites>
</phpunit>
"#;

const TEST_BOOTSTRAP_PHP: &str = r"<?php declare(strict_types=1);

use Shopware\Core\TestBootstrapper;

return (new TestBootstrapper())
    ->addCallingPlugin()
    ->setForceInstallPlugins(true)
    ->bootstrap()
    ->getClassLoader();
";

const WORKFLOW_YAML: &str = r"name: CI

on:
  pull_request:
  push:
    branches: [main, master, trunk]

permissions:
  contents: read

concurrency:
  group: ${{ github.workflow }}-${{ github.event.pull_request.number || github.ref }}
  cancel-in-progress: ${{ github.event_name == 'pull_request' }}

jobs:
  format:
    name: Code style
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: shopware/github-actions/extension-verifier@main
        with:
          action: format

  validate:
    name: Validate (${{ matrix.check-against }} Shopware version)
    runs-on: ubuntu-latest
    strategy:
      fail-fast: false
      matrix:
        check-against: [lowest, highest]
    steps:
      - uses: actions/checkout@v7
      - uses: shopware/github-actions/extension-verifier@main
        with:
          action: check
          check-against: ${{ matrix.check-against }}
          # The code style job runs these.
          exclude: php-cs-fixer,prettier
";

const WORKFLOW_PHPUNIT_YAML: &str = r"
  phpunit:
    name: PHPUnit (Shopware ${{ matrix.shopware }})
    runs-on: ubuntu-latest
    strategy:
      fail-fast: false
      matrix:
        shopware: [{versions}]
    steps:
      - name: Find the latest release
        id: versions
        uses: shopware/github-actions/versions@main
        with:
          major: v${{ matrix.shopware }}.
      - uses: shopware/github-actions/setup-extension@main
        with:
          extensionName: {name}
          shopwareVersion: ${{ steps.versions.outputs.latest-version }}
          # Older releases depend on packages with known vulnerabilities.
          allow-insecure-versions: 'true'
      - uses: shopware/github-actions/phpunit@main
        with:
          extensionName: {name}
";
