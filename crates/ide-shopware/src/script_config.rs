//! Resolve the short keys of services.config.app against the owning app only.
use std::sync::Arc;
use swlsp_extension::{ExtensionIndexer, ShopwareExtension};
use swlsp_ide::hover::{escape_markdown, hover_protocol_range, markdown_hover};
use swlsp_lsp::{
    BoxError, CompletionProvider, CompletionRequest, Context, DefinitionRequest,
    GotoDefinitionProvider, HoverProvider, HoverRequest, ProviderResult, SyntaxContext,
};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_twig::query::string_content_range as twig_string_content_range;
use swlsp_systemconfig::{SystemConfigField, SystemConfigIndexer, find_all_system_config_fields};
use swlsp_uriutil::filepath;

pub(crate) struct ScriptConfig {
    pub index: Arc<SystemConfigIndexer>,
    pub extensions: Arc<ExtensionIndexer>,
    pub xml: Arc<crate::script_xml::ScriptXml>,
}

struct Site {
    fields: Vec<SystemConfigField>,
    key: String,
    range: protocol::Range,
}

impl Site {
    fn selected(&self) -> Option<&SystemConfigField> {
        self.fields.iter().find(|f| f.name == self.key)
    }
}

impl ScriptConfig {
    pub(crate) fn fields(
        &self,
        app: &ShopwareExtension,
    ) -> Result<Vec<SystemConfigField>, BoxError> {
        let path = filepath::join(&[&app.path, "Resources", "config", "config.xml"]);
        let mut fields = if let Some(doc) = self.xml.get(&path) {
            let Some(root) = doc.root() else {
                return Ok(Vec::new());
            };
            find_all_system_config_fields(&root, doc.line_index(), &path)
        } else {
            self.index
                .entries_for_file(&path)?
                .iter()
                .filter_map(|entry| {
                    let name = entry
                        .name
                        .strip_prefix(&entry.namespace)?
                        .strip_prefix('.')?;
                    Some(SystemConfigField {
                        name: name.to_owned(),
                        label: entry.label.clone(),
                        r#type: entry.r#type.clone(),
                        component: entry.component.clone(),
                        file_path: entry.file_path.clone(),
                        line: entry.line,
                    })
                })
                .collect()
        };
        fields.sort_by(|a, b| a.name.cmp(&b.name));
        fields.dedup_by(|a, b| a.name == b.name);
        Ok(fields)
    }

    fn site(&self, ctx: &Context, syntax: &SyntaxContext) -> Option<Site> {
        let uri = &syntax.document.as_ref()?.uri;
        if !uri.contains("scripts") || ctx.is_cancelled() {
            return None;
        }
        let literal = swlsp_twig::script_config_key_at(syntax.node.as_ref()?)?;
        let path = swlsp_uriutil::path(uri).ok()?;
        if !swlsp_twig::is_script_path(&path) {
            return None;
        }
        let app = self.extensions.find_app_for_file(&path).ok()??;
        let range =
            hover_protocol_range(twig_string_content_range(&literal)?, syntax.line_index()?);
        Some(Site {
            fields: self.fields(&app).ok()?,
            key: swlsp_parser_twig::query::string_value(&literal).unwrap_or_default(),
            range,
        })
    }
}

fn detail(field: &SystemConfigField) -> String {
    [field.r#type.as_str(), &field.component, &field.label]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

impl CompletionProvider for ScriptConfig {
    fn get_completions(
        &self,
        ctx: &Context,
        request: &CompletionRequest,
    ) -> Vec<protocol::CompletionItem> {
        let Some(site) = self.site(ctx, request) else {
            return Vec::new();
        };
        if site.range.start.line != site.range.end.line {
            return Vec::new();
        }
        site.fields
            .into_iter()
            .take_while(|_| !ctx.is_cancelled())
            .map(|field| protocol::CompletionItem {
                label: field.name.clone(),
                detail: detail(&field),
                kind: Some(protocol::CompletionItemKind::PROPERTY),
                text_edit: Some(swlsp_ide::completion::common::text_edit(
                    site.range, field.name,
                )),
                ..Default::default()
            })
            .collect()
    }

    fn trigger_characters(&self) -> Vec<String> {
        Vec::new()
    }
}

impl GotoDefinitionProvider for ScriptConfig {
    fn get_definition(
        &self,
        ctx: &Context,
        request: &DefinitionRequest,
    ) -> Vec<protocol::Location> {
        let Some(site) = self.site(ctx, request) else {
            return Vec::new();
        };
        let Some(field) = site.selected() else {
            return Vec::new();
        };
        vec![swlsp_ide::definition::php_common::unclamped_line_location(
            &field.file_path,
            field.line,
        )]
    }
}

impl HoverProvider for ScriptConfig {
    fn get_hover(
        &self,
        ctx: &Context,
        request: &HoverRequest,
    ) -> ProviderResult<Option<protocol::Hover>> {
        let Some(site) = self.site(ctx, request) else {
            return Ok(None);
        };
        Ok(site.selected().map(|field| {
            markdown_hover(
                format!(
                    "**App configuration** {}\n\n{}",
                    escape_markdown(&field.name),
                    escape_markdown(&detail(field))
                ),
                Some(site.range),
            )
        }))
    }
}
