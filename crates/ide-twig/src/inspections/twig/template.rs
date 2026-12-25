//! Missing template inspection with suggestion and create-file quick fixes.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;
use swlsp_uriutil::filepath;

use crate::diagnostics::TemplateAnalyzer;
use serde::{Deserialize, Serialize};
use swlsp_language::LanguageId;
use swlsp_lsp::{
    BoxError, Context, FixContext, FixId, FixPresentation, FixResolution, Inspection,
    InspectionDefinition, InspectionScope, ProblemDefinition, QuickFix, RewriteQuickFix, bind_fix,
};
use swlsp_lsp_protocol as protocol;
use swlsp_php::PhpIndex;
use swlsp_rewrite::{CreateFilePlan, WorkspacePlan};
use swlsp_twig::TwigIndexer;

use super::{clean_path, map_string};
use crate::inspections::{BoundInspection, SuggestionFix, resolve_anchor, suggestion_bound_fixes};

const CREATE_TEMPLATE_FIX_ID: &str = "create-template";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CreateTemplatePayload {
    #[serde(default)]
    name: String,
    #[serde(default)]
    uri: String,
}

pub fn new_template(
    root: &str,
    twig_index: Option<Arc<TwigIndexer>>,
    php_index: Option<PhpIndex>,
) -> Arc<dyn Inspection> {
    let root = root.to_owned();
    Arc::new(BoundInspection {
        definition: InspectionDefinition {
            id: "twig.template".into(),
            description: "References to templates that do not exist, and PHP render calls for templates marked abstract.",
            domain: "twig",
            scope: InspectionScope::Framework,
            languages: vec![LanguageId::Php, LanguageId::Twig],
            problems: ["twig.template.abstract", "twig.template.missing"]
                .into_iter()
                .map(|code| ProblemDefinition {
                    id: code.into(),
                    source: "twig".into(),
                    default_severity: protocol::DiagnosticSeverity::ERROR,
                    disabled_by_default: false,
                })
                .collect(),
        },
        analyzers: vec![Arc::new(
            TemplateAnalyzer::new(twig_index, php_index).with_workspace_root(&root),
        )],
        fixes: vec![Arc::new(SuggestionFix), Arc::new(CreateTemplateFix)],
        bind: Some(Arc::new(move |code, payload| {
            if code.as_str() != "twig.template.missing" {
                return Vec::new();
            }
            let mut bound = suggestion_bound_fixes(payload);
            let name = map_string(payload, "templateName");
            if let Some(target) = safe_template_creation_target(&root, &name) {
                bound.push(bind_fix(
                    CREATE_TEMPLATE_FIX_ID,
                    CreateTemplatePayload {
                        name,
                        uri: swlsp_uriutil::file_uri(&target),
                    },
                ));
            }
            bound
        })),
    })
}

struct CreateTemplateFix;

impl QuickFix for CreateTemplateFix {
    fn id(&self) -> FixId {
        FixId::from(CREATE_TEMPLATE_FIX_ID)
    }

    fn present(
        &self,
        _ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        let payload: CreateTemplatePayload = fix.fix_payload()?;
        if payload.name.is_empty() || payload.uri.is_empty() {
            return Ok(None);
        }
        Ok(Some(FixPresentation {
            title: format!("Symfony: Create template '{}'", payload.name),
            kind: Some(protocol::CodeActionKind::QUICKFIX),
            preferred: false,
            resolution: FixResolution::Eager,
        }))
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for CreateTemplateFix {
    fn supports_fix_all(&self) -> bool {
        false
    }

    fn build(&self, _ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        let payload: CreateTemplatePayload = fix.fix_payload()?;
        resolve_anchor(fix)?;
        Ok(WorkspacePlan {
            creates: vec![CreateFilePlan {
                uri: payload.uri,
                content: String::new(),
            }],
            ..WorkspacePlan::default()
        })
    }
}

/// A non-existing `templates/<name>` file below the workspace root, also after
/// resolving symlinks.
fn safe_template_creation_target(root: &str, name: &str) -> Option<String> {
    if root.trim().is_empty() {
        return None;
    }
    let name = name.trim();
    let name = name.strip_prefix('/').unwrap_or(name);
    if name.is_empty()
        || name.starts_with('@')
        || name.contains([':', '\\'])
        || !swlsp_textutil::lowercase(name).ends_with(".twig")
    {
        return None;
    }
    let clean = clean_path(name);
    if clean == "." || clean == ".." || clean.starts_with("../") {
        return None;
    }
    let root_path = filepath::abs(root).ok()?;
    let target = filepath::join(&[root_path.as_str(), "templates", &clean]);
    filepath::rel_within(&root_path, &target)?;
    match std::fs::metadata(&target) {
        Ok(_) => return None,
        Err(error) if error.kind() != ErrorKind::NotFound => return None,
        Err(_) => {}
    }
    let canonical_root = std::fs::canonicalize(&root_path).ok()?;
    let mut existing = Path::new(&target).parent()?;
    loop {
        match std::fs::metadata(existing) {
            Ok(_) => break,
            Err(error) if error.kind() != ErrorKind::NotFound => return None,
            Err(_) => {}
        }
        existing = existing.parent()?;
    }
    if !std::fs::canonicalize(existing)
        .ok()?
        .starts_with(canonical_root)
    {
        return None;
    }
    Some(target)
}
