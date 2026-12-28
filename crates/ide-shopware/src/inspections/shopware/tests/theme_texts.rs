use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use swlsp_ide::codeaction::testing::{GenerationTestHost, snapshot};
use swlsp_lsp::{Context, TextDocument};
use swlsp_shopware::{ResolvedVersion, SupportedVersions, VersionSource};
use swlsp_store::{Indexer, ParsedFile};
use swlsp_theme::ThemeConfigIndexer;
use swlsp_uriutil::file_uri;

use crate::inspections::shopware::*;
use crate::inspections::test_support::{fix_context, inspect, quick_fix_with_id};
use crate::theme_texts::Themes;

const PLUGIN: (&str, &str) = (
    "composer.json",
    r#"{"extra": {"shopware-plugin-class": "Acme\\Plant\\AcmePlant"}}"#,
);
const THEME: &str = r#"{
  "config": {
    "fields": {
      "leaf": {
        "label": {"en-GB": "Leaf", "de-DE": "Blatt"},
        "type": "color",
        "helpText": {"en-GB": "The color"}
      }
    }
  }
}
"#;
const STRIPPED: &str = r#"{
  "config": {
    "fields": {
      "leaf": {
        "type": "color"
      }
    }
  }
}
"#;
const ENGLISH: &str = r#"{
    "sw-theme": {
        "AcmePlant": {
            "default": {
                "default": {
                    "default": {
                        "leaf": {
                            "label": "Leaf",
                            "helpText": "The color"
                        }
                    }
                }
            }
        }
    }
}
"#;

#[allow(clippy::field_reassign_with_default)]
fn version(minor: i64, patch: i64) -> SupportedVersions {
    let mut version = ResolvedVersion::default();
    version.known = true;
    version.source = VersionSource::Explicit;
    version.version.major = 6;
    version.version.minor = minor;
    version.version.patch = patch;
    version.into()
}

/// The message for the theme in `theme/`, and the files its fix changes or
/// creates, `None` when it is not offered. The other files are on disk.
fn run(
    files: &[(&str, &str)],
    theme: &str,
    versions: SupportedVersions,
) -> Option<(String, Option<BTreeMap<String, String>>)> {
    let root = tempfile::tempdir().unwrap();
    let path = |name: &str| root.path().join(name).to_string_lossy().into_owned();
    let index = Arc::new(ThemeConfigIndexer::new(root.path().join("cache"), None).unwrap());
    let theme_json = "theme/src/Resources/theme.json";
    for (name, source) in files.iter().chain(&[(theme_json, theme)]) {
        let name = if name.contains('/') || name.starts_with("../") {
            (*name).to_owned()
        } else {
            format!("theme/{name}")
        };
        std::fs::create_dir_all(Path::new(&path(&name)).parent().unwrap()).unwrap();
        std::fs::write(path(&name), source).unwrap();
        index
            .index(&ParsedFile::new(path(&name), source.as_bytes().to_vec()))
            .unwrap();
    }
    let inspection = new_theme_texts(Themes { index, versions });
    let uri = file_uri(&path(theme_json));
    let document = Arc::new(TextDocument::new(uri.clone(), theme, 4));
    let problems = inspect(inspection.as_ref(), &document);
    assert!(problems.len() < 2);
    let problem = problems.first()?;
    let mut host = GenerationTestHost::default();
    host.snapshots.insert(uri.clone(), snapshot(&uri, theme, 4));
    let context = fix_context(&document, problem, &problem.fixes[0], Some(Arc::new(host)));
    let fix = quick_fix_with_id(inspection.as_ref(), MOVE_THEME_TEXTS_FIX_ID);
    let ctx = Context::background();
    let changes = fix.present(&ctx, &context).unwrap().map(|_| {
        let plan = fix.as_rewrite().unwrap().build(&ctx, &context).unwrap();
        let name = |uri: &str| {
            uri.strip_prefix(&file_uri(&path("theme")))
                .unwrap()
                .rsplit_once("/Resources/")
                .unwrap()
                .1
                .to_owned()
        };
        let edited = plan
            .documents
            .iter()
            .map(|document| (name(&document.uri), document.apply().unwrap()));
        let created = plan
            .creates
            .iter()
            .map(|file| (name(&file.uri), file.content.clone()));
        edited.chain(created).collect()
    });
    Some((problem.message.clone(), changes))
}

fn fixed(files: &[(&str, &str)], theme: &str) -> Option<BTreeMap<String, String>> {
    run(files, theme, version(7, 1)).unwrap().1
}

#[test]
fn the_texts_move_into_new_snippet_files() {
    let (message, changes) = run(&[PLUGIN], THEME, version(7, 1)).unwrap();
    assert_eq!(
        message,
        "Shopware 6.8 ignores label and helpText in theme.json (and 1 more in this file): the theme manager reads them from Administration snippets"
    );
    let changes = changes.unwrap();
    let directory = "app/administration/src/snippet";
    assert_eq!(changes.len(), 3);
    assert_eq!(changes["theme.json"], STRIPPED);
    assert_eq!(changes[&format!("{directory}/en-GB.json")], ENGLISH);
    assert!(changes[&format!("{directory}/de-DE.json")].contains("\"label\": \"Blatt\""));
}

#[test]
fn existing_snippets_win() {
    let own = "theme/src/Resources/app/administration/src/snippet";
    let english = format!("{own}/en-GB.json");
    let german = format!("{own}/de.json");
    let source = r#"{
  "sw-theme": {
    "AcmePlant": {"default": {"default": {"default": {"leaf": {"label": "Mine"}}}}}
  }
}
"#;
    let changes = fixed(&[PLUGIN, (&english, source), (&german, "{}\n")], THEME).unwrap();
    assert_eq!(
        changes["app/administration/src/snippet/en-GB.json"],
        source.replace("\"Mine\"", "\"Mine\", \"helpText\": \"The color\"")
    );
    // One file for the whole language takes the only German locale.
    assert!(changes["app/administration/src/snippet/de.json"].contains("\"label\": \"Blatt\""));
    assert_eq!(changes.len(), 3);

    // A snippet file the texts do not fit into.
    for source in ["{", "[]", r#"{"sw-theme": "a"}"#] {
        assert_eq!(fixed(&[PLUGIN, (&english, source)], THEME), None);
    }
}

#[test]
fn the_theme_and_its_parents_must_be_known() {
    let other = (
        "other/composer.json",
        r#"{"extra": {"shopware-plugin-class": "Acme\\Base"}}"#,
    );
    let other_theme = (
        "other/src/Resources/theme.json",
        r#"{"config": {"fields": {"leaf": {"tab": "look", "block": "green"}}}}"#,
    );
    assert_eq!(fixed(&[], THEME), None);
    assert_eq!(fixed(&[("composer.json", "{}")], THEME), None);

    let child = THEME.replacen(
        '{',
        "{\n  \"configInheritance\": [\"@Storefront\", \"@Base\"],",
        1,
    );
    assert_eq!(fixed(&[PLUGIN], &child), None);
    assert!(fixed(&[PLUGIN], &child.replace("@Base", "@Base/Base")).is_some());
    let changes = fixed(&[PLUGIN, other, other_theme], &child).unwrap();
    let english = &changes["app/administration/src/snippet/en-GB.json"];
    let snippets: serde_json::Value = serde_json::from_str(english).unwrap();
    assert_eq!(
        snippets["sw-theme"]["AcmePlant"]["look"]["green"]["default"]["leaf"]["label"],
        "Leaf"
    );
}

#[test]
fn an_app_needs_english_snippets() {
    let manifest = (
        "theme/src/manifest.xml",
        "<manifest><meta><name>AcmePlant</name></meta></manifest>",
    );
    let changes = fixed(&[manifest], THEME).unwrap();
    assert_eq!(changes["app/administration/snippet/en-GB.json"], ENGLISH);
    let german = THEME.replace("en-GB", "de-DE");
    assert_eq!(fixed(&[manifest], &german), None);
}

#[test]
fn older_versions_still_read_the_theme() {
    for versions in [
        version(7, 0),
        version(6, 10),
        ResolvedVersion::default().into(),
    ] {
        assert_eq!(run(&[PLUGIN], THEME, versions), None);
    }
    assert_eq!(run(&[PLUGIN], STRIPPED, version(8, 0)), None);
}
