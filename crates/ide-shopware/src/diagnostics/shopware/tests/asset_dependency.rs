//! The general asset dependency hint and the quick fixes it shares with the
//! Store rule.

use std::sync::Arc;

use swlsp_indexer::{CancelToken, FileScanner};
use swlsp_uriutil::file_uri;

use super::store_composer::compliance;
use crate::diagnostics::{AssetDependencyAnalyzer, ProblemAnalyzer, ShopwareStoreComposerAnalyzer};
use crate::inspections::test_support::{check_diagnostics, check_fix};
use crate::inspections::{
    REQUIRE_ASSET_DEPENDENCY_FIX_ID, REQUIRE_DEV_ASSET_DEPENDENCY_FIX_ID,
    SUGGEST_ASSET_DEPENDENCY_FIX_ID, new_asset_dependency, new_store_composer,
};

struct Plugin {
    directory: tempfile::TempDir,
    _cache: tempfile::TempDir,
    paths: Arc<FileScanner>,
    uri: String,
}

impl Plugin {
    fn shipping(files: &[&str]) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let root = directory.path();
        let paths = Arc::new(
            FileScanner::new(root.to_str().unwrap(), cache.path().join("paths.db"), None).unwrap(),
        );
        let uri = file_uri(root.join("composer.json").to_str().unwrap());
        let plugin = Self {
            directory,
            _cache: cache,
            paths,
            uri,
        };
        plugin.ship(files);
        plugin
    }

    fn ship(&self, files: &[&str]) {
        for file in files {
            let path = self.directory.path().join("src/Resources/app").join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "export default {};").unwrap();
        }
        self.paths.index_all(&CancelToken::new()).unwrap();
    }

    fn analyzer(&self, store: bool) -> AssetDependencyAnalyzer {
        AssetDependencyAnalyzer::new(self.paths.clone(), compliance(Some(store)).unwrap())
    }
}

const ADMIN: &str = "administration/src/main.js";
const STOREFRONT: &str = "storefront/src/main.ts";

#[test]
fn hints_at_packages_the_manifest_does_not_mention() {
    let plugin = Plugin::shipping(&[ADMIN, STOREFRONT]);
    let hint = new_asset_dependency(plugin.analyzer(false));
    let missing = r#"{"type":"shopware-platform-plugin","{|shopware.composer.asset-dependency:require|}":{"shopware/core":"~6.7.0"}}"#;
    let (_, problems) = check_diagnostics(hint.as_ref(), &plugin.uri, missing);
    assert!(
        problems[0]
            .message
            .contains("shopware/administration and shopware/storefront")
    );
    for source in [
        r#"{"type":"shopware-platform-plugin","require":{"shopware/platform":"*"}}"#,
        r#"{"type":"shopware-platform-plugin","require":{"shopware/administration":"*"},"require-dev":{"shopware/storefront":"*"}}"#,
        r#"{"type":"shopware-platform-plugin","suggest":{"shopware/administration":"a","shopware/storefront":"b"}}"#,
        r#"{"type":"library","description":"shopware-platform-plugin","require":{}}"#,
    ] {
        check_diagnostics(hint.as_ref(), &plugin.uri, source);
    }
    // The Store rule reports it instead.
    let store = new_asset_dependency(plugin.analyzer(true));
    let plain = r#"{"type":"shopware-platform-plugin","require":{"shopware/core":"~6.7.0"}}"#;
    check_diagnostics(store.as_ref(), &plugin.uri, plain);
    // Nothing to declare without an entry point.
    let empty = Plugin::shipping(&[]);
    let hint = new_asset_dependency(empty.analyzer(false));
    check_diagnostics(hint.as_ref(), &empty.uri, plain);
}

#[test]
fn a_new_entry_point_changes_the_declared_inputs() {
    let plugin = Plugin::shipping(&[]);
    let hint = plugin.analyzer(false);
    let document = swlsp_lsp::TextDocument::new(
        plugin.uri.clone(),
        r#"{"type":"shopware-platform-plugin"}"#,
        1,
    );
    let before = hint.input_revision(&document);
    plugin.ship(&[ADMIN]);
    assert_ne!(before, hint.input_revision(&document));
}

const MANIFEST: &str = r#"{
    "name": "acme/plugin",
    "type": "shopware-platform-plugin",
    "{|shopware.composer.asset-dependency:require|}": {
        "php": ">=8.2",
        "shopware/core": "~6.6.0 || ~6.7.0",
        "acme/library": "^1.0"
    },
    "autoload": {}
}
"#;

#[test]
fn fixes_copy_the_core_constraint_and_are_never_preferred() {
    let plugin = Plugin::shipping(&[ADMIN]);
    let hint = new_asset_dependency(plugin.analyzer(false));
    let source = MANIFEST.replace("{|shopware.composer.asset-dependency:require|}", "require");
    for (id, title, after) in [
        (
            REQUIRE_ASSET_DEPENDENCY_FIX_ID,
            "Add shopware/administration to require (every shop needs it)",
            source.replace(
                "~6.7.0\",\n",
                "~6.7.0\",\n        \"shopware/administration\": \"~6.6.0 || ~6.7.0\",\n",
            ),
        ),
        (
            REQUIRE_DEV_ASSET_DEPENDENCY_FIX_ID,
            "Add shopware/administration to require-dev (for development only)",
            source.replace(
                "    },\n",
                "    },\n    \"require-dev\": {\n        \"shopware/administration\": \"~6.6.0 || ~6.7.0\"\n    },\n",
            ),
        ),
        (
            SUGGEST_ASSET_DEPENDENCY_FIX_ID,
            "Add shopware/administration to suggest (optional)",
            source.replace(
                "    },\n",
                "    },\n    \"suggest\": {\n        \"shopware/administration\": \"Needed for the Administration extension of this plugin\"\n    },\n",
            ),
        ),
    ] {
        let presentation = check_fix(hint.as_ref(), &plugin.uri, MANIFEST, id, &after);
        assert_eq!(presentation.title, title);
        assert!(!presentation.preferred);
    }
}

#[test]
fn fixes_extend_an_existing_section() {
    let plugin = Plugin::shipping(&[ADMIN, STOREFRONT]);
    let hint = new_asset_dependency(plugin.analyzer(false));
    check_fix(
        hint.as_ref(),
        &plugin.uri,
        r#"{
  "type": "shopware-platform-plugin",
  "{|shopware.composer.asset-dependency:require|}": {"shopware\/core": "~6.7.0"},
  "require-dev": {
    "phpunit/phpunit": "^11"
  }
}"#,
        REQUIRE_DEV_ASSET_DEPENDENCY_FIX_ID,
        r#"{
  "type": "shopware-platform-plugin",
  "require": {"shopware\/core": "~6.7.0"},
  "require-dev": {
    "shopware/administration": "~6.7.0",
    "shopware/storefront": "~6.7.0",
    "phpunit/phpunit": "^11"
  }
}"#,
    );
    // A core requirement written with an escaped slash is not repeated.
    check_fix(
        hint.as_ref(),
        &plugin.uri,
        r#"{"type": "shopware-platform-plugin", "{|shopware.composer.asset-dependency:require|}": {"shopware\/core": "~6.7.0"}}"#,
        REQUIRE_ASSET_DEPENDENCY_FIX_ID,
        r#"{"type": "shopware-platform-plugin", "require": {"shopware/administration": "~6.7.0", "shopware/storefront": "~6.7.0", "shopware\/core": "~6.7.0"}}"#,
    );
}

#[test]
fn only_applicable_fixes_are_offered() {
    let plugin = Plugin::shipping(&[ADMIN]);
    let ids = |inspection: &dyn swlsp_lsp::Inspection, source: &str| -> Vec<String> {
        crate::inspections::test_support::inspect(
            inspection,
            &crate::inspections::test_support::document(&plugin.uri, source),
        )
        .iter()
        .filter(|problem| problem.id.as_str().ends_with(".asset-dependency"))
        .flat_map(|problem| problem.fixes.iter().map(|fix| fix.id.as_str().to_owned()))
        .collect()
    };
    // Without a core constraint there is no version to copy.
    let hint = new_asset_dependency(plugin.analyzer(false));
    assert_eq!(
        ids(hint.as_ref(), r#"{"type":"shopware-platform-plugin"}"#),
        [SUGGEST_ASSET_DEPENDENCY_FIX_ID]
    );
    // A development requirement does not satisfy the Store rule.
    let store = new_store_composer(
        ShopwareStoreComposerAnalyzer::new(compliance(Some(true))).with_paths(plugin.paths.clone()),
    );
    assert_eq!(
        ids(
            store.as_ref(),
            r#"{"type":"shopware-platform-plugin","require":{"shopware/core":"~6.7.0"}}"#
        ),
        [
            REQUIRE_ASSET_DEPENDENCY_FIX_ID,
            SUGGEST_ASSET_DEPENDENCY_FIX_ID
        ]
    );
}
