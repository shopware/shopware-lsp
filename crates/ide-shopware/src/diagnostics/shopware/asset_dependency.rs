//! Plugins shipping Administration or Storefront scripts without declaring
//! the package they extend.

use std::sync::Arc;

use serde_json::{Map, Value, json};
use swlsp_indexer::FileScanner;
use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionScope, InspectionSpec, Problem, TextDocument};
use swlsp_uriutil::filepath;

use super::json_keys::nearest_key_range;
use super::store_composer::{StoreComplianceResolver, store_compliance_enabled};
use super::util::warning;
use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer};

const PLUGIN_TYPE: &str = "shopware-platform-plugin";
const ASSETS: [(u64, &str); 2] = [(1, "administration"), (2, "storefront")];

/// The applications the extension at `dir` has an indexed entry point for,
/// as bits of [`ASSETS`]. Editing an existing entry file cannot change it.
pub(super) fn shipped_assets(paths: Option<&FileScanner>, dir: &str) -> Result<u64, BoxError> {
    let Some(index) = paths else {
        return Ok(0);
    };
    let mut bits = 0;
    for (bit, app) in ASSETS {
        'layouts: for base in ["src/Resources/app", "Resources/app"] {
            for main in ["main.js", "main.ts"] {
                let path = filepath::join(&[dir, base, app, "src", main]);
                if index.is_indexed(&path)? {
                    bits |= bit;
                    break 'layouts;
                }
            }
        }
    }
    Ok(bits)
}

/// The packages of the shipped `assets` that none of the `sections` of
/// `composer` declares.
pub(super) fn undeclared_packages(
    composer: &Map<String, Value>,
    assets: u64,
    sections: &[&str],
) -> Vec<String> {
    if constraint(composer, "require", "shopware/platform").is_some() {
        return Vec::new();
    }
    ASSETS
        .into_iter()
        .filter(|(bit, _)| assets & bit != 0)
        .map(|(_, app)| format!("shopware/{app}"))
        .filter(|package| {
            !sections
                .iter()
                .any(|section| constraint(composer, section, package).is_some())
        })
        .collect()
}

/// The non-blank text `composer` gives `package` in `section`.
fn constraint<'a>(
    composer: &'a Map<String, Value>,
    section: &str,
    package: &str,
) -> Option<&'a str> {
    composer
        .get(section)?
        .get(package)?
        .as_str()
        .filter(|constraint| !constraint.trim().is_empty())
}

/// What the quick fixes need: the packages, and the constraint of
/// `shopware/core`, which Shopware releases them together with.
pub(super) fn dependency_payload(composer: &Map<String, Value>, packages: &[String]) -> Value {
    json!({
        "packages": packages,
        "constraint": constraint(composer, "require", "shopware/core").unwrap_or_default(),
    })
}

/// The general counterpart of the Store rule: a hint for every plugin that
/// is not checked for the Store.
#[derive(Clone)]
pub struct AssetDependencyAnalyzer {
    paths: Arc<FileScanner>,
    compliance: Arc<dyn StoreComplianceResolver>,
}

impl AssetDependencyAnalyzer {
    pub fn new(paths: Arc<FileScanner>, compliance: Arc<dyn StoreComplianceResolver>) -> Self {
        Self { paths, compliance }
    }
}

pub(crate) const ASSET_DEPENDENCY: &str = "shopware.composer.asset-dependency";

impl DeclaredAnalyzer for AssetDependencyAnalyzer {
    const INSPECTION: InspectionSpec = InspectionSpec {
        id: "shopware.composer.asset_dependency",
        description: "Plugins that ship Administration or Storefront scripts while their composer.json does not mention shopware/administration or shopware/storefront.",
        domain: "shopware",
        scope: InspectionScope::Framework,
        languages: &[LanguageId::Json],
        source: "shopware-lsp",
        codes: &[ASSET_DEPENDENCY],
    };
}

fn is_plugin_manifest(document: &TextDocument) -> bool {
    filepath::base(&document.uri) == "composer.json" && document.source().contains(PLUGIN_TYPE)
}

impl ProblemAnalyzer for AssetDependencyAnalyzer {
    fn input_revision(&self, document: &TextDocument) -> Option<u64> {
        // Only a plugin's `composer.json` is checked: against the extension
        // configuration and the indexed entry points.
        if !is_plugin_manifest(document) {
            return Some(0);
        }
        let dir = filepath::dir(&swlsp_uriutil::path(&document.uri).ok()?);
        Some(
            self.compliance
                .revision()?
                .wrapping_mul(4)
                .wrapping_add(shipped_assets(Some(&self.paths), &dir).ok()?),
        )
    }

    fn analyze(
        &self,
        _ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        if !is_plugin_manifest(document) {
            return Ok(Vec::new());
        }
        let (Some(root), Ok(Value::Object(composer))) =
            (document.root(), serde_json::from_str(document.source()))
        else {
            return Ok(Vec::new());
        };
        let dir = filepath::dir(&swlsp_uriutil::path(&document.uri)?);
        if composer.get("type").and_then(Value::as_str) != Some(PLUGIN_TYPE)
            // The Store rule reports it there, as a warning.
            || store_compliance_enabled(Some(&self.compliance), &dir)
        {
            return Ok(Vec::new());
        }
        let missing = undeclared_packages(
            &composer,
            shipped_assets(Some(&self.paths), &dir)?,
            &["require", "require-dev", "suggest"],
        );
        if missing.is_empty() {
            return Ok(Vec::new());
        }
        let mut problem = warning(
            ASSET_DEPENDENCY,
            nearest_key_range(&root, &["require"]),
            format!(
                "This plugin ships scripts extending {}, which composer.json does not mention",
                missing.join(" and ")
            ),
        );
        problem.payload = Some(dependency_payload(&composer, &missing));
        Ok(vec![problem])
    }
}
