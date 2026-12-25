//! Quick fixes declaring the Administration or Storefront package a plugin
//! extends. Whether every shop needs it is the author's decision, so none of
//! them is preferred.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use swlsp_lsp::{
    BoundFix, BoxError, Context, DiagnosticId, FixContext, FixId, FixPresentation, FixResolution,
    Inspection, QuickFix, RewriteQuickFix, bind_fix,
};
use swlsp_lsp_protocol::{CodeActionKind, DiagnosticSeverity};
use swlsp_rewrite::{Builder, DocumentPlan, HandleError, WorkspacePlan};

use super::snippet_files::missing_snippet_edits;
use crate::diagnostics::{
    ASSET_DEPENDENCY, AssetDependencyAnalyzer, DeclaredAnalyzer, ShopwareStoreComposerAnalyzer,
};
use crate::inspections::{BoundInspection, resolve_anchor};

pub const REQUIRE_ASSET_DEPENDENCY_FIX_ID: &str = "composer.asset-dependency.require";
pub const REQUIRE_DEV_ASSET_DEPENDENCY_FIX_ID: &str = "composer.asset-dependency.require-dev";
pub const SUGGEST_ASSET_DEPENDENCY_FIX_ID: &str = "composer.asset-dependency.suggest";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Dependency {
    packages: Vec<String>,
    constraint: String,
}

pub fn new_asset_dependency(analyzer: AssetDependencyAnalyzer) -> Arc<dyn Inspection> {
    let mut definition = AssetDependencyAnalyzer::INSPECTION.definition();
    for problem in &mut definition.problems {
        problem.default_severity = DiagnosticSeverity::HINT;
    }
    Arc::new(BoundInspection {
        definition,
        analyzers: vec![Arc::new(analyzer)],
        fixes: fixes(),
        bind: Some(Arc::new(bind)),
    })
}

pub fn new_store_composer(analyzer: ShopwareStoreComposerAnalyzer) -> Arc<dyn Inspection> {
    Arc::new(BoundInspection {
        definition: ShopwareStoreComposerAnalyzer::INSPECTION.definition(),
        analyzers: vec![Arc::new(analyzer)],
        fixes: fixes(),
        bind: Some(Arc::new(bind)),
    })
}

fn bind(code: &DiagnosticId, payload: &Map<String, Value>) -> Vec<BoundFix> {
    let Ok(dependency) = serde_json::from_value::<Dependency>(Value::Object(payload.clone()))
    else {
        return Vec::new();
    };
    if dependency.packages.is_empty() {
        return Vec::new();
    }
    let mut fixes = Vec::new();
    if !dependency.constraint.is_empty() {
        fixes.push(REQUIRE_ASSET_DEPENDENCY_FIX_ID);
        // The Store rule is not satisfied by a development requirement.
        if code.as_str() == ASSET_DEPENDENCY {
            fixes.push(REQUIRE_DEV_ASSET_DEPENDENCY_FIX_ID);
        }
    }
    fixes.push(SUGGEST_ASSET_DEPENDENCY_FIX_ID);
    fixes
        .into_iter()
        .map(|id| bind_fix(id, dependency.clone()))
        .collect()
}

fn fixes() -> Vec<Arc<dyn QuickFix>> {
    vec![
        Arc::new(DeclareAssetDependency {
            id: REQUIRE_ASSET_DEPENDENCY_FIX_ID,
            section: "require",
            purpose: "every shop needs it",
        }),
        Arc::new(DeclareAssetDependency {
            id: REQUIRE_DEV_ASSET_DEPENDENCY_FIX_ID,
            section: "require-dev",
            purpose: "for development only",
        }),
        Arc::new(DeclareAssetDependency {
            id: SUGGEST_ASSET_DEPENDENCY_FIX_ID,
            section: "suggest",
            purpose: "optional",
        }),
    ]
}

/// Adds the packages to one section of `composer.json`.
struct DeclareAssetDependency {
    id: &'static str,
    section: &'static str,
    purpose: &'static str,
}

impl QuickFix for DeclareAssetDependency {
    fn id(&self) -> FixId {
        FixId::from(self.id)
    }

    fn present(
        &self,
        _ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        let dependency: Dependency = fix.fix_payload()?;
        Ok(Some(FixPresentation {
            title: format!(
                "Add {} to {} ({})",
                dependency.packages.join(" and "),
                self.section,
                self.purpose
            ),
            kind: Some(CodeActionKind::QUICKFIX),
            preferred: false,
            resolution: FixResolution::Lazy,
        }))
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for DeclareAssetDependency {
    fn supports_fix_all(&self) -> bool {
        false
    }

    fn build(&self, _ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        resolve_anchor(fix)?;
        let dependency: Dependency = fix.fix_payload()?;
        let document = &fix.document;
        let wanted = wanted_manifest(self.section, &dependency, document.source());
        let edits = missing_snippet_edits(&wanted, document.source()).ok_or(HandleError::Stale)?;
        let mut builder = Builder::new(document.source());
        for (range, text) in edits {
            builder.replace_range(range, text)?;
        }
        Ok(WorkspacePlan {
            documents: vec![
                DocumentPlan::new(
                    document.uri.clone(),
                    Some(document.version),
                    document.source_arc().clone(),
                    builder.finish()?,
                )
                .with_line_index(document.line_index_arc().clone()),
            ],
            ..WorkspacePlan::default()
        })
    }
}

/// The entries to add, behind the ones they are to follow: a section behind
/// `require` or `type`, a requirement behind `shopware/core`. Those exist in
/// the plugin's own manifest, so only the packages are missing from it.
fn wanted_manifest(section: &str, dependency: &Dependency, source: &str) -> String {
    let mut entries = Vec::new();
    // Keys are compared as written: one with escaped slashes is no anchor.
    if section == "require" && source.contains("\"shopware/core\"") {
        entries.push(format!(
            "\"shopware/core\": {}",
            json!(dependency.constraint)
        ));
    }
    entries.extend(dependency.packages.iter().map(|package| {
        let value = match (section, package.as_str()) {
            ("suggest", "shopware/administration") => {
                "Needed for the Administration extension of this plugin"
            }
            ("suggest", _) => "Needed for the Storefront extension of this plugin",
            _ => &dependency.constraint,
        };
        format!("{}: {}", json!(package), json!(value))
    }));
    let require = if section == "require" || dependency.constraint.is_empty() {
        ""
    } else {
        "\"require\": {}, "
    };
    format!(
        "{{\"type\": \"\", {require}\"{section}\": {{{}}}}}",
        entries.join(", ")
    )
}
