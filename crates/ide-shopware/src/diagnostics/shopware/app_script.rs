//! App script diagnostics: unavailable hook services and missing manifest
//! permissions.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::json;
use swlsp_appscript::Index as AppScriptIndex;
use swlsp_extension::ExtensionIndexer;
use swlsp_lsp::{BoxError, Context, DiagnosticId, Problem, TextDocument};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_parser_twig::query;
use swlsp_syntax::SyntaxNodeExt;
use swlsp_uriutil::filepath;

use crate::diagnostics::ProblemAnalyzer;

/// Unavailable hook services and missing manifest read permissions in app
/// scripts.
#[derive(Clone)]
pub struct AppScriptAnalyzer {
    index: Option<Arc<AppScriptIndex>>,
    extensions: Option<Arc<ExtensionIndexer>>,
}

impl AppScriptAnalyzer {
    pub fn new(
        index: Option<Arc<AppScriptIndex>>,
        extensions: Option<Arc<ExtensionIndexer>>,
    ) -> Self {
        Self { index, extensions }
    }
}

impl ProblemAnalyzer for AppScriptAnalyzer {
    fn input_revision(&self, document: &swlsp_lsp::TextDocument) -> Option<u64> {
        if !document.uri.contains("scripts") {
            return Some(0);
        }
        let extensions = self
            .extensions
            .as_ref()
            .map_or(0, |extensions| extensions.repository().revision());
        Some(crate::diagnostics::inputs(&self.index).wrapping_add(extensions))
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        let Some(index) = &self.index else {
            return Ok(Vec::new());
        };
        if !document.uri.contains("scripts") {
            return Ok(Vec::new());
        }
        let path = swlsp_uriutil::path(&document.uri)?;
        let (Some(hook_name), Some(root)) =
            (swlsp_appscript::script_hook_name(&path), document.root())
        else {
            return Ok(Vec::new());
        };
        let mut problems = Vec::new();
        let mut blocks = HashMap::new();
        let mut entities = Vec::new();
        for node in swlsp_twig::script_service_accesses(&root) {
            ctx.check()?;
            let available = match blocks.entry(swlsp_twig::script_blocks(&node)) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let context = index.services_for_blocks(&hook_name, entry.key())?;
                    entry.insert(context)
                }
            };
            let text = node.text_string();
            let service = text.trim();
            if available.found && !available.services.contains_key(service) {
                problems.push(Problem {
                    id: DiagnosticId::from("app_script.service-unavailable"),
                    range: node.range_trimmed_trivia(),
                    message: format!("Service '{service}' is not available in hook '{hook_name}'"),
                    severity: Some(DiagnosticSeverity::ERROR),
                    source: "shopware-lsp".to_owned(),
                    payload: Some(json!({"hook": hook_name, "service": service})),
                    ..Problem::default()
                });
            }
            if service == "repository"
                && let Some(call) = query::function_call_at(&node)
                && let Some(argument) = query::call_argument(&call, 0, "entityName")
                && let Some(literal) = argument
                    .children()
                    .find(|child| child.kind() == swlsp_parser_twig::syntax::TWIG_LITERAL_STRING)
                && query::string_is_static(&literal)
                && swlsp_shopware_dal::is_twig_entity_reference(&literal)
                && let Some(entity) = query::string_value(&literal).filter(|name| !name.is_empty())
                && let Some(range) = swlsp_ide::hover::twig_string_content_range(&literal)
            {
                entities.push((entity, range));
            }
        }
        if entities.is_empty() {
            return Ok(problems);
        }
        let Some(extensions) = &self.extensions else {
            return Ok(problems);
        };
        let Some(app) = extensions.find_app_for_file(&path)? else {
            return Ok(problems);
        };
        let read_permissions: HashSet<&str> = app
            .permissions
            .iter()
            .filter(|permission| permission.operation == "read")
            .map(|permission| permission.entity.as_str())
            .collect();
        for (entity, range) in entities {
            ctx.check()?;
            if read_permissions.contains("*") || read_permissions.contains(entity.as_str()) {
                continue;
            }
            problems.push(Problem {
                id: DiagnosticId::from("app_script.permission-missing"),
                range,
                message: format!(
                    "App manifest needs read permission for entity '{}'",
                    entity.as_str()
                ),
                severity: Some(DiagnosticSeverity::ERROR),
                source: "shopware-lsp".to_owned(),
                payload: Some(json!({
                    "entity": entity.as_str(),
                    "manifest": filepath::join(&[app.path.as_str(), "manifest.xml"]),
                })),
                ..Problem::default()
            });
        }
        Ok(problems)
    }
}
