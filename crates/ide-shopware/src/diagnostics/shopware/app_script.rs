//! App script diagnostics: unavailable hook services and missing manifest
//! permissions.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::dal_entity::{has_core, unknown_is_actionable};
use crate::dal_criteria::{Catalog, check::closest};
use crate::script_config::ScriptConfig;
use crate::script_xml::ScriptXml;
use serde_json::json;
use swlsp_appscript::Index as AppScriptIndex;
use swlsp_extension::ExtensionIndexer;
use swlsp_lsp::{BoxError, Context, DiagnosticId, Problem, TextDocument};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_shopware_dal::{Definition, FieldPath};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};
use swlsp_twig::ScriptServiceCall;

mod permissions;
mod sync;
use permissions::{EntityAccess, Permissions};

use crate::diagnostics::ProblemAnalyzer;

/// Hook services, response use, app-local keys and repository access.
#[derive(Clone)]
pub struct AppScriptAnalyzer {
    index: Option<Arc<AppScriptIndex>>,
    extensions: Option<Arc<ExtensionIndexer>>,
    catalog: Option<Arc<Catalog>>,
    config: Option<Arc<ScriptConfig>>,
    xml: Arc<ScriptXml>,
}

impl AppScriptAnalyzer {
    pub fn new(
        index: Option<Arc<AppScriptIndex>>,
        extensions: Option<Arc<ExtensionIndexer>>,
    ) -> Self {
        Self {
            index,
            extensions,
            catalog: None,
            config: None,
            xml: Arc::default(),
        }
    }

    pub(crate) fn with_resources(
        mut self,
        catalog: Option<Arc<Catalog>>,
        config: Option<Arc<ScriptConfig>>,
        xml: Arc<ScriptXml>,
    ) -> Self {
        self.catalog = catalog;
        self.config = config;
        self.xml = xml;
        self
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
            .map_or(0, |extensions| extensions.app_revision());
        let dal = self
            .catalog
            .as_ref()
            .map_or(Some(0), |catalog| catalog.input_revision())?;
        let config = self
            .config
            .as_ref()
            .map_or(0, |config| crate::diagnostics::inputs(&config.index));
        Some(
            crate::diagnostics::inputs(&self.index)
                .wrapping_add(extensions)
                .wrapping_add(self.xml.revision())
                .wrapping_add(dal)
                .wrapping_add(config),
        )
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
        let (Some(hook_name), Some(root)) = (index.hook_for_script(&path)?, document.root()) else {
            return Ok(Vec::new());
        };
        let mut problems = Vec::new();
        let mut blocks = HashMap::new();
        let mut entities = Vec::new();
        let mut keys = Vec::new();
        let mut config_reads = Vec::new();
        for access in swlsp_twig::script_service_accesses(&root) {
            ctx.check()?;
            let node = access.member;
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
            if let Some(unused) = access.unused_response
                && available.hook.is_some()
                && available.services.contains_key("response")
                && let Some(problem) = unused_response(document, unused)
            {
                problems.push(problem);
            }
            match access.call {
                Some(ScriptServiceCall::ConfigKey(literal)) => {
                    if let Some(key) = literal_name(document, &literal) {
                        keys.push(key);
                    }
                }
                Some(ScriptServiceCall::ConfigRead(method)) => {
                    config_reads.push(method.range_trimmed_trivia());
                }
                Some(ScriptServiceCall::Entity {
                    literal,
                    criteria,
                    write,
                }) => {
                    if swlsp_shopware_dal::is_twig_entity_reference(&literal)
                        && let Some((entity, range)) = literal_name(document, &literal)
                    {
                        let access = if service == "repository" {
                            EntityAccess::Read
                        } else {
                            EntityAccess::writer(write.as_deref())
                        };
                        entities.push(EntityUse {
                            entity,
                            range,
                            access,
                            criteria,
                        });
                    }
                }
                Some(ScriptServiceCall::Sync(operations)) => {
                    for operation in operations {
                        ctx.check()?;
                        if let Some(usage) = sync::check(document, &operation, &mut problems) {
                            entities.push(usage);
                        }
                    }
                }
                None => {}
            }
        }
        if entities.is_empty() && keys.is_empty() && config_reads.is_empty() {
            problems.sort_by_key(|p| p.range.start());
            return Ok(problems);
        }
        let app = match &self.extensions {
            Some(extensions) => extensions.find_app_for_file(&path)?,
            None => None,
        };
        if let (Some(config), Some(app)) = (&self.config, &app)
            && !keys.is_empty()
        {
            check_keys(ctx, &config.fields(app)?, keys, &mut problems)?;
        }
        if !entities.is_empty() || !config_reads.is_empty() {
            let permissions = app
                .as_ref()
                .and_then(|app| Permissions::for_app(app, &self.xml));
            if let Some(grants) = &permissions {
                for range in config_reads {
                    grants.read("system_config", range, &mut problems);
                }
            }
            if !entities.is_empty() {
                self.check_entities(
                    ctx,
                    document,
                    app.as_ref(),
                    permissions.as_ref(),
                    entities,
                    &mut problems,
                )?;
            }
        }
        problems.sort_by_key(|problem| problem.range.start());
        problems.dedup_by(|a, b| a.id == b.id && a.range == b.range && a.payload == b.payload);
        Ok(problems)
    }
}

fn check_keys(
    ctx: &Context,
    fields: &[swlsp_systemconfig::SystemConfigField],
    keys: Vec<(String, TextRange)>,
    problems: &mut Vec<Problem>,
) -> Result<(), BoxError> {
    if fields.is_empty() {
        return Ok(());
    }
    for (key, range) in keys {
        ctx.check()?;
        if !fields.iter().any(|field| field.name == key) {
            let suggestion = closest(&key, fields.iter().map(|field| field.name.as_str()));
            problems.push(unknown(
                "app_script.unknown-config-key",
                "app configuration key",
                &key,
                range,
                suggestion,
            ));
        }
    }
    Ok(())
}

impl AppScriptAnalyzer {
    fn check_entities(
        &self,
        ctx: &Context,
        document: &TextDocument,
        app: Option<&swlsp_extension::ShopwareExtension>,
        permissions: Option<&Permissions<'_>>,
        entities: Vec<EntityUse>,
        problems: &mut Vec<Problem>,
    ) -> Result<(), BoxError> {
        let snapshot = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.snapshot(ctx));
        let definitions = snapshot
            .as_ref()
            .map_or(&[][..], |s| s.definitions.as_slice());
        let mut own_entities = None;
        let mut checked = HashSet::new();
        for usage in entities {
            ctx.check()?;
            if !definitions
                .iter()
                .any(|definition| definition.name == usage.entity)
            {
                if let (Some(app), Some(extensions)) = (app, &self.extensions) {
                    let owned = match &own_entities {
                        Some(names) => names,
                        None => own_entities.insert(self.xml.custom_entities(extensions, app)?),
                    };
                    if owned
                        .entities
                        .iter()
                        .any(|entity| entity.name.value == usage.entity)
                    {
                        continue;
                    }
                }
                if let Some(problem) = usage.unknown(definitions) {
                    problems.push(problem);
                    continue;
                }
            }
            let Some(permissions) = permissions else {
                continue;
            };
            match usage.access {
                EntityAccess::Other => continue,
                EntityAccess::Read => permissions.read(&usage.entity, usage.range, problems),
                EntityAccess::Upsert | EntityAccess::Delete => {
                    permissions.write(&usage, definitions, problems);
                    continue;
                }
            }
            if let Some(criteria) = usage.criteria
                && !definitions.is_empty()
                && checked.insert((criteria.text_range(), usage.entity.clone()))
            {
                let mut seen = HashSet::from([usage.entity.as_str()]);
                crate::script_criteria::repository_reads(
                    ctx,
                    definitions,
                    &usage.entity,
                    document.source(),
                    &criteria,
                    |entity, range| {
                        if seen.insert(entity) {
                            permissions.read(entity, range, problems);
                        }
                    },
                )?;
            }
        }
        Ok(())
    }
}

fn unused_response(document: &TextDocument, unused: swlsp_twig::UnusedResponse) -> Option<Problem> {
    let source = document.source();
    let start = usize::from(unused.range.start());
    let original = source.get(start..usize::from(unused.range.end()))?;
    let replacement = if let Some(name) = &unused.variable {
        let prefix = source.get(..start)?.rsplit('\n').next()?;
        let indent = if prefix.trim().is_empty() { prefix } else { "" };
        let newline = if source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        format!("{original}{newline}{indent}{{% do hook.setResponse({name}) %}}")
    } else {
        format!("hook.setResponse({original})")
    };
    Some(Problem {
        id: DiagnosticId::from("app_script.response-unused"),
        range: unused.range,
        message: "This response is discarded. Pass it to hook.setResponse() to send it.".to_owned(),
        severity: Some(DiagnosticSeverity::WARNING),
        source: "shopware-lsp".to_owned(),
        payload: Some(json!({"variable":unused.variable})),
        fixes: vec![swlsp_ide::inspections::rewrite_node_fix(
            "Set the hook response",
            original,
            replacement,
            false,
        )],
        ..Problem::default()
    })
}

fn literal_name(document: &TextDocument, literal: &SyntaxNode) -> Option<(String, TextRange)> {
    let range = swlsp_parser_twig::query::string_content_range(literal)?;
    let path = FieldPath::in_source(document.source(), range)?;
    if path.value.is_empty()
        || !path.is_closed_literal(document.source())
        || path.value.contains('\\')
    {
        return None;
    }
    Some((path.value.to_owned(), range))
}

struct EntityUse {
    entity: String,
    range: TextRange,
    access: EntityAccess,
    criteria: Option<SyntaxNode>,
}

impl EntityUse {
    fn unknown(&self, definitions: &[Definition]) -> Option<Problem> {
        if definitions.is_empty() {
            return None;
        }
        let suggestion = closest(&self.entity, definitions.iter().map(|d| d.name.as_str()));
        unknown_is_actionable(&self.entity, has_core(definitions), suggestion.is_some()).then(
            || {
                unknown(
                    "app_script.unknown-entity",
                    "DAL entity",
                    &self.entity,
                    self.range,
                    suggestion,
                )
            },
        )
    }
}

fn unknown(
    code: &str,
    subject: &str,
    name: &str,
    range: TextRange,
    suggestion: Option<&str>,
) -> Problem {
    let mut problem = super::util::warning(code, range, format!("Unknown {subject} '{name}'."));
    problem.payload = Some(json!({"name":name,"suggestions":suggestion.as_slice()}));
    if let Some(replacement) = suggestion {
        problem
            .message
            .push_str(&format!(" Did you mean '{replacement}'?"));
        problem.fixes.push(swlsp_ide::inspections::rewrite_node_fix(
            format!("Replace with '{replacement}'"),
            name,
            replacement,
            false,
        ));
    }
    problem
}
