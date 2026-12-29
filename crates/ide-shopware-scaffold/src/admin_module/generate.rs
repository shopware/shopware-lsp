//! Describes and generates Administration modules in one edit, for a client
//! without the description open in an editor, such as the MCP server.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;
use swlsp_lsp::{
    BoxError, CommandFunc, CommandProvider, Context, WorkspaceEditHost, resolve_optional_document,
};
use swlsp_rewrite::{Builder, CreateFilePlan, DocumentPlan, WorkspacePlan};
use swlsp_scaffold_protocol::{
    AdminModuleGenerateRequest, AdminModuleGenerateResponse, GENERATE_ADMIN_MODULE_COMMAND,
};
use swlsp_shopware_adminmodule::{self as adminmodule, CONFIG_RELATIVE_PATH};
use swlsp_shopware_entityschema::find_plugin_context;
use swlsp_uriutil::{file_uri, filepath};

use super::Generator;
use super::action::{addition, module_name};
use super::plan::{self, Snapshot};

/// The files to write for the described modules of a plugin.
struct Planned {
    plan: WorkspacePlan,
    /// The URI of the description.
    description: String,
    modules: Vec<String>,
    notes: Vec<String>,
}

#[derive(Clone)]
pub struct AdminModuleGenerateProvider {
    root: String,
    generator: Generator,
    host: Arc<dyn WorkspaceEditHost>,
}

impl AdminModuleGenerateProvider {
    pub fn new(root: String, generator: Generator, host: Arc<dyn WorkspaceEditHost>) -> Self {
        Self {
            root,
            generator,
            host,
        }
    }

    /// The names of the entities the plugin defines, to help with a wrong
    /// one.
    fn known_entities(&self, plugin_root: &str) -> String {
        let names: Vec<String> = self
            .generator
            .entities(plugin_root)
            .into_iter()
            .map(|entity| entity.name)
            // An extension class has no entity of its own.
            .filter(|name| !name.is_empty())
            .collect();
        if names.is_empty() {
            "the plugin defines no entity".to_owned()
        } else {
            format!("the plugin defines {}", names.join(", "))
        }
    }

    /// `source`, the description of the plugin, with a module for each of
    /// `entities` that has none.
    fn described(
        &self,
        plugin_root: &str,
        source: &str,
        entities: &[String],
    ) -> Result<String, BoxError> {
        let mut source = source.to_owned();
        for entity in entities.iter().map(|entity| entity.trim()) {
            let config = adminmodule::parse(&source)
                .map_err(|error| format!("{CONFIG_RELATIVE_PATH}: {error}"))?;
            if config
                .modules
                .values()
                .any(|module| module.entity == entity)
            {
                continue;
            }
            let name = module_name(entity).ok_or_else(|| {
                format!(
                    "entity {entity:?} cannot name a module, it needs a vendor prefix such as acme_review; {}",
                    self.known_entities(plugin_root)
                )
            })?;
            let (offset, text) = addition(&source, &name, entity).ok_or_else(|| {
                format!("module {name:?} cannot be added to {CONFIG_RELATIVE_PATH}; add it there and call this again without entities")
            })?;
            source.insert_str(usize::from(offset), &text);
        }
        Ok(source)
    }

    fn plan(
        &self,
        ctx: &Context,
        request: &AdminModuleGenerateRequest,
    ) -> Result<Planned, BoxError> {
        let directory = filepath::clean(&swlsp_uriutil::path(&request.directory_uri)?);
        let plugin_root = find_plugin_context(&self.root, &directory)?.root;
        let description = filepath::join(&[plugin_root.as_str(), CONFIG_RELATIVE_PATH]);
        // Open documents are read as the editor has them.
        let read = |path: &str| -> Result<Option<Snapshot>, BoxError> {
            if !std::path::Path::new(path).exists() {
                return Ok(None);
            }
            Ok(
                resolve_optional_document(ctx, self.host.as_ref(), &file_uri(path))?
                    .map(|snapshot| (snapshot.document.source().to_owned(), snapshot.version)),
            )
        };
        let existing = read(&description)?;
        if existing.is_none() && request.entities.is_empty() {
            return Err(format!(
                "the plugin describes no Administration module; name the entities to generate one for ({})",
                self.known_entities(&plugin_root)
            )
            .into());
        }
        let before = existing.as_ref().map_or("", |(source, _)| source.as_str());
        let source = self.described(&plugin_root, before, &request.entities)?;
        let generation = self.generator.generate(&plugin_root, &source)?;
        if !generation.problems.is_empty() {
            let problems: Vec<String> = generation
                .problems
                .iter()
                .map(|problem| format!("{}: {}", problem.path.join("."), problem.message))
                .collect();
            return Err(format!(
                "{CONFIG_RELATIVE_PATH} does not fit the entities: {}; {}",
                problems.join("; "),
                self.known_entities(&plugin_root)
            )
            .into());
        }
        ctx.check()?;
        let mut plan = plan::workspace_plan(plan::changes(&generation, &read)?)?;
        let uri = file_uri(&description);
        match &existing {
            None => plan.creates.insert(
                0,
                CreateFilePlan {
                    uri: uri.clone(),
                    content: source,
                },
            ),
            Some((old, version)) if *old != source => {
                let mut builder = Builder::new(old);
                builder.replace_range(
                    swlsp_syntax::TextRange::up_to(swlsp_syntax::TextSize::of(old.as_str())),
                    source,
                )?;
                plan.documents.insert(
                    0,
                    DocumentPlan::new(&uri, *version, old.as_str(), builder.finish()?),
                );
            }
            Some(_) => {}
        }
        Ok(Planned {
            plan,
            description: uri,
            modules: generation.modules.into_keys().collect(),
            notes: generation.notes,
        })
    }

    pub fn generate(
        &self,
        ctx: &Context,
        args: Option<&Value>,
    ) -> Result<AdminModuleGenerateResponse, BoxError> {
        ctx.check()?;
        let request: AdminModuleGenerateRequest = crate::scaffold::decode_args(
            args,
            "missing Administration module request",
            "invalid Administration module request",
        )?;
        let Planned {
            plan,
            description,
            modules,
            notes,
        } = self.plan(ctx, &request)?;
        ctx.check()?;
        let changed =
            !(plan.creates.is_empty() && plan.documents.is_empty() && plan.deletes.is_empty());
        Ok(AdminModuleGenerateResponse {
            edit: changed
                .then(|| self.host.workspace_edit(ctx, &plan))
                .transpose()?,
            primary_file_uri: description,
            modules,
            notes,
        })
    }
}

impl CommandProvider for AdminModuleGenerateProvider {
    fn commands(&self, _ctx: &Context) -> BTreeMap<String, CommandFunc> {
        let provider = self.clone();
        let generate: CommandFunc =
            Arc::new(move |ctx, args| Ok(serde_json::to_value(provider.generate(ctx, args)?)?));
        BTreeMap::from([(GENERATE_ADMIN_MODULE_COMMAND.to_owned(), generate)])
    }
}

#[cfg(test)]
#[path = "generate_tests.rs"]
mod tests;
