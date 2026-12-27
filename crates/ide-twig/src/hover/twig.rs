//! Twig variable, global, PHP member, `sw_icon`, and documentation hover.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::Arc;

use swlsp_extension::ExtensionIndexer;
use swlsp_lsp::{Context, HoverProvider, HoverRequest, ProviderResult};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax::{
    TWIG_ACCESSOR, TWIG_ASSIGNMENT, TWIG_FOR_BLOCK, TWIG_LITERAL_NAME,
};
use swlsp_php::PhpIndex;
use swlsp_php_semantic::{Flags, SymbolKind};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_theme::IconProvider;
use swlsp_twig::{OriginKind, PhpAccessResolver, TwigIndexer};
use swlsp_uriutil::filepath;

use crate::hover::{
    hover_protocol_range, markdown_hover, rel_or, request_byte_range, request_offset, request_uri,
    twig_string_content_range,
};

type HoverResult = ProviderResult<Option<protocol::Hover>>;

fn config_hover(member: &swlsp_twig::CmsConfigMember) -> String {
    let field = &member.field;
    if member.is_source {
        return format!("**CMS configuration** `{}.source` · `string`", field.name);
    }
    let mut text = format!(
        "**CMS configuration** `{}.value` · `{}`",
        field.name,
        field.kind.ty()
    );
    if let Some(value) = &field.default_value {
        let fence = "`".repeat(1 + value.matches('`').count());
        let _ = write!(text, "\n\nDefault {fence}{value}{fence}");
    }
    text
}

pub struct TwigHoverProvider {
    icon_provider: Option<IconProvider>,
    project_root: String,
    server: Option<swlsp_lsp::WeakServer>,
    php: Option<PhpIndex>,
    twig: Option<Arc<TwigIndexer>>,
}

impl TwigHoverProvider {
    pub fn new(
        project_root: impl Into<String>,
        extensions: Option<Arc<ExtensionIndexer>>,
        php: Option<PhpIndex>,
        twig: Option<Arc<TwigIndexer>>,
    ) -> Self {
        let project_root = project_root.into();
        Self {
            icon_provider: extensions
                .map(|extensions| crate::icon_provider(project_root.clone(), extensions)),
            project_root,
            server: None,
            php,
            twig,
        }
    }

    pub(crate) fn with_server(mut self, server: swlsp_lsp::WeakServer) -> Self {
        self.server = Some(server);
        self
    }

    fn name_hover(&self, ctx: &Context, request: &HoverRequest, node: &SyntaxNode) -> HoverResult {
        let (Some(root), Some(name), Some(index)) = (
            request.root.as_ref(),
            twigquery::closest_node_of_kind(node, &[TWIG_LITERAL_NAME]),
            request.line_index(),
        ) else {
            return Ok(None);
        };
        let member = name.ancestors().skip(1).find(|current| {
            current.kind() == TWIG_ACCESSOR
                && swlsp_twig::accessor_member_name_node(current).as_ref() == Some(&name)
        });
        if member.is_none()
            && !swlsp_twig::is_variable_use(&name)
            && !name
                .parent()
                .is_some_and(|p| matches!(p.kind(), TWIG_ASSIGNMENT | TWIG_FOR_BLOCK))
        {
            return Ok(None);
        }
        let path = swlsp_uriutil::path(request_uri(request))?;
        let resolver = PhpAccessResolver::for_suggestions(self.php.as_ref(), self.twig.as_deref())
            .for_document(root);
        let range = Some(hover_protocol_range(name.range_trimmed_trivia(), index));
        let member_hover = if member.is_some() {
            let Some(hover) = self.php_member_hover(&path, request, &name, &resolver)? else {
                return Ok(None);
            };
            Some(hover)
        } else {
            None
        };
        let trace = resolver.variable_origins(&path, root, &name, &|| ctx.is_cancelled());
        if ctx.is_cancelled() {
            return Ok(None);
        }
        let mut hover = match member_hover {
            Some(hover) => Some(hover),
            None => self.variable_hover(&path, root, &name, &resolver, &trace, range)?,
        };
        if (member.is_some() || swlsp_twig::is_variable_use(&name))
            && let Some(ty) =
                resolver.narrowed_type_at(&path, root, member.as_ref().unwrap_or(&name))
        {
            let text = format!("**Type in this branch** `{ty}`");
            match &mut hover {
                Some(hover) => {
                    let _ = write!(hover.contents.value, "\n\n{text}");
                }
                None => hover = Some(markdown_hover(text, range)),
            }
        }
        let Some(mut hover) = hover else {
            return Ok(None);
        };
        super::origin::append_origins(
            &mut hover.contents.value,
            trace,
            request,
            ctx,
            self.server.as_ref(),
            self.php.as_ref(),
        );
        Ok(Some(hover))
    }

    fn php_member_hover(
        &self,
        template_path: &str,
        request: &HoverRequest,
        name_node: &SyntaxNode,
        resolver: &PhpAccessResolver<'_>,
    ) -> HoverResult {
        let (Some(root), Some(php)) = (request.root.as_ref(), self.php.as_ref()) else {
            return Ok(None);
        };
        let Some((accessor, resolution)) =
            resolver.resolve_named_access(template_path, root, name_node)
        else {
            return Ok(None);
        };
        let mut sections = Vec::new();
        if let Some(ty) = resolver.script_facade(
            template_path,
            &accessor,
            &resolution.receiver,
            &resolution.name,
        ) {
            sections.push(format!(
                "**App script service** `services.{}` · `{ty}`",
                resolution.name
            ));
        } else if let Some(member) =
            resolver.cms_config_member(&resolution.receiver, &resolution.name)
        {
            sections.push(config_hover(&member));
        } else if resolution.members.is_empty()
            && let Some((name, ty)) = resolver
                .array_keys(&resolution.receiver)
                .into_iter()
                .find(|(name, _)| name == &resolution.name)
        {
            let label = if resolver
                .translated_fields(template_path, root, &accessor)
                .is_some()
            {
                "Shopware translated field"
            } else {
                "Array key"
            };
            sections.push(format!("**{label}** `{name}` · `{ty}`"));
        }
        let mut seen = HashSet::new();
        for member in &resolution.members {
            let symbol = &member.symbol;
            if !seen.insert(symbol.id.clone()) {
                continue;
            }
            let signature = match symbol.kind {
                SymbolKind::Property => format!("{}: {}", symbol.fully_qualified, member.ty),
                SymbolKind::Method => format!("{}(): {}", symbol.fully_qualified, member.ty),
                SymbolKind::ClassConstant | SymbolKind::EnumCase => {
                    php.constant_symbol_name(symbol)
                }
                _ => symbol.fully_qualified.to_string(),
            };
            let mut value = format!("```php\n{signature}\n```");
            if !symbol.doc_summary().is_empty() {
                value.push_str("\n\n");
                value.push_str(symbol.doc_summary());
            }
            if symbol.flags.has(Flags::DEPRECATED) {
                value.push_str("\n\n**Deprecated**");
            }
            sections.push(value);
        }
        if resolution.name == "data"
            && let Some((class, data)) =
                resolver.cms_data_for_slot(template_path, root, &accessor, &resolution.receiver)
        {
            sections.push(format!("CMS data `{data}` from `{class}::enrich()`"));
        }
        if sections.is_empty() {
            return Ok(None);
        }
        let Some(line_index) = request.line_index() else {
            return Ok(None);
        };
        Ok(Some(markdown_hover(
            sections.join("\n\n---\n\n"),
            Some(hover_protocol_range(
                resolution.name_node.range_trimmed_trivia(),
                line_index,
            )),
        )))
    }

    fn variable_hover(
        &self,
        path: &str,
        root: &SyntaxNode,
        node: &SyntaxNode,
        resolver: &PhpAccessResolver<'_>,
        trace: &swlsp_twig::OriginTrace,
        range: Option<protocol::Range>,
    ) -> HoverResult {
        let name = node.text_string().trim().to_owned();
        let first = trace.steps.first();
        if let Some(step) = first.filter(|step| step.root.as_ref() == Some(root)) {
            match step.kind {
                OriginKind::Loop | OriginKind::LoopKey => {
                    let mut text = format!("**Twig loop variable** `{name}`");
                    if !step.ty.is_unknown() {
                        let _ = write!(text, "\n\nPHP type: `{}`", step.ty);
                    }
                    return Ok(Some(markdown_hover(text, range)));
                }
                OriginKind::Assignment | OriginKind::With => {
                    let ty = resolver.local_type(path, root, node);
                    let mut text = format!("**Twig variable** `{name}`");
                    if !ty.is_unknown() {
                        let _ = write!(text, " · `{ty}`");
                    }
                    return Ok(Some(markdown_hover(text, range)));
                }
                _ => {}
            }
        }
        if !swlsp_twig::is_variable_use(node) {
            return Ok(None);
        }
        if let Some(ty) = resolver.script_variable_at(path, root, node) {
            let text = if name == "services" {
                let names = ty
                    .fields()
                    .iter()
                    .map(|field| format!("`{}`", field.name))
                    .collect::<Vec<_>>();
                format!("**App script services**\n\n{}", names.join(", "))
            } else {
                format!("**App script {name}** `{ty}`")
            };
            return Ok(Some(markdown_hover(text, range)));
        }
        if matches!(
            first.map(|step| &step.kind),
            Some(OriginKind::Annotation | OriginKind::Types)
        ) && let Some(declaration) = resolver.declarations_for(root).get(&name)
        {
            let mut markdown = format!(
                "**Twig variable** `{name}`\n\nDeclared type: `{}`",
                declaration.ty
            );
            if declaration.from_types_tag {
                let status = if declaration.optional {
                    "Optional"
                } else {
                    "Required"
                };
                let _ = write!(markdown, "\n\n{status} in the Twig `types` tag.");
            }
            if !declaration.documentation.is_empty() {
                markdown.push_str("\n\n");
                markdown.push_str(&declaration.documentation);
            }
            return Ok(Some(markdown_hover(markdown, range)));
        }
        if !matches!(
            first.map(|s| &s.kind),
            Some(OriginKind::Global | OriginKind::Render(_))
        ) {
            if let Some(ty) = resolver.inherited_variable(path, root, node) {
                return Ok(Some(markdown_hover(
                    format!("**Inherited Twig variable** `{name}` · `{ty}`"),
                    range,
                )));
            }
            if first.is_some() {
                return Ok(Some(markdown_hover(
                    format!("**Inherited Twig variable** `{name}`"),
                    range,
                )));
            }
        }
        self.external_variable_hover(path, &name, range)
    }

    fn external_variable_hover(
        &self,
        path: &str,
        name: &str,
        range: Option<protocol::Range>,
    ) -> HoverResult {
        if let Some(php) = self.php.as_ref() {
            let names = self.twig.as_deref().map_or_else(
                || swlsp_twig::template_names(path),
                |twig| twig.template_names(path),
            );
            let variables = php.twig_template_variables(&names)?;
            if let Some(variable) = variables.iter().find(|variable| variable.name == name) {
                let display = rel_or(&self.project_root, &variable.file);
                return Ok(Some(markdown_hover(
                    format!(
                        "**Twig variable** `{}`\n\nPHP type: `{}`\n\nProvided by `{}` for `{}`.",
                        variable.name,
                        variable.ty,
                        filepath::to_slash(&display),
                        variable.template
                    ),
                    range,
                )));
            }
        }
        let Some(twig) = self.twig.as_deref() else {
            return Ok(None);
        };
        let globals = twig.get_globals(name)?;
        let Some(global) = globals.first() else {
            return Ok(None);
        };
        let type_name = if global.ty.is_empty() {
            "mixed"
        } else {
            global.ty.as_str()
        };
        let mut markdown = format!(
            "**Twig global** `{}`\n\nPHP type: `{type_name}`\n\nSource: {}.",
            global.name, global.source
        );
        if !global.service_id.is_empty() {
            let _ = write!(markdown, "\n\nService: `{}`", global.service_id);
        }
        if !global.file.is_empty() {
            let display = rel_or(&self.project_root, &global.file);
            let _ = write!(
                markdown,
                "\n\nDeclared in `{}`.",
                filepath::to_slash(&display)
            );
        }
        if globals.len() > 1 {
            let _ = write!(markdown, "\n\n{} indexed definitions.", globals.len());
        }
        Ok(Some(markdown_hover(markdown, range)))
    }

    fn struct_extension_hover(&self, request: &HoverRequest) -> Option<protocol::Hover> {
        let root = request.root.as_ref()?;
        let path = swlsp_uriutil::path(request_uri(request)).ok()?;
        let read = PhpAccessResolver::for_suggestions(self.php.as_ref(), self.twig.as_deref())
            .for_document(root)
            .struct_extension_at(&path, root, request_offset(request)?)?;
        let mut text = format!("**Struct extension** `{}`", read.name);
        if !read.ty.is_unknown() {
            let _ = write!(text, " · `{}`", read.ty);
        }
        text.push_str("\n\n**Added by**\n");
        for target in &read.targets {
            text.push_str("\n- ");
            text.push_str(&super::origin::source_link(
                &target.path,
                target.range,
                target.live_source.clone(),
            ));
        }
        Some(markdown_hover(
            text,
            request_byte_range(request, Some(read.range)),
        ))
    }

    fn icon_hover(&self, request: &HoverRequest, node: &SyntaxNode) -> HoverResult {
        if !twigquery::string_in_tag(node, &["sw_icon"]) {
            return Ok(None);
        }
        let Some(icon_provider) = self.icon_provider.as_ref() else {
            return Ok(None);
        };
        let literal = twigquery::literal_string_at(node);
        let icon_name = literal
            .as_ref()
            .and_then(twigquery::string_value)
            .unwrap_or_default();
        let icon_range = literal.as_ref().and_then(twig_string_content_range);
        let config = twigquery::hash_string_map(node);
        let pack = config
            .get("pack")
            .cloned()
            .unwrap_or_else(|| "default".to_owned());
        let icon_path = icon_provider.icon(&pack, &icon_name);
        if icon_path.is_empty() {
            return Ok(None);
        }
        let image_uri = if icon_path.starts_with('/') {
            swlsp_uriutil::file_uri(&icon_path)
        } else {
            let document_path = swlsp_uriutil::path(request_uri(request))?;
            match filepath::rel(&filepath::dir(&document_path), &icon_path) {
                Ok(relative) => relative,
                Err(_) => swlsp_uriutil::file_uri(&icon_path),
            }
        };
        let display = rel_or(&self.project_root, &icon_path);
        Ok(Some(markdown_hover(
            format!(
                "**Icon**: `{icon_name}`\n\n**Pack**: `{pack}`\n\n**Preview**:\n\n![{icon_name}]({image_uri})\n\n**Path**: `{display}`"
            ),
            request_byte_range(request, icon_range),
        )))
    }
}

fn append_twig_documentation(
    hover: Option<protocol::Hover>,
    documentation: &str,
) -> Option<protocol::Hover> {
    let mut hover = hover?;
    if documentation.is_empty() {
        return Some(hover);
    }
    if !hover.contents.value.is_empty() {
        hover.contents.value.push_str("\n\n");
    }
    hover.contents.kind = protocol::MarkupKind::Markdown;
    hover.contents.value.push_str(documentation);
    Some(hover)
}

impl HoverProvider for TwigHoverProvider {
    fn get_hover(&self, ctx: &Context, request: &HoverRequest) -> HoverResult {
        if ctx.is_cancelled() || !request_uri(request).to_lowercase().ends_with(".twig") {
            return Ok(None);
        }
        let Some(node) = request.node.as_ref() else {
            return Ok(None);
        };
        let documentation = swlsp_twig::documentation_for_node(node);
        let literal_path = twigquery::literal_string_at(node)
            .map(|_| swlsp_uriutil::path(request_uri(request)).unwrap_or_default());
        if let (Some(twig), Some(root), Some(path)) = (
            self.twig.as_deref(),
            request.root.as_ref(),
            literal_path.as_deref(),
        ) && let Some(arg) = twig.cms_slot_argument(path, root, node)
            && let Some(slot) = arg.slot()
        {
            return Ok(Some(markdown_hover(
                format!(
                    "**CMS block slot** `{}` in `{}`\n\nDefault element `{}`. The element can be replaced in Shopping Experiences.",
                    arg.name, arg.block.name, slot.element
                ),
                request_byte_range(request, Some(arg.range)),
            )));
        }
        if let (Some(twig), Some(path)) = (self.twig.as_ref(), literal_path)
            && let Some(swlsp_twig::IncludeSuggestions { names, preferred }) =
                twig.include_suggestions(&path, node, &|| ctx.is_cancelled())
            && !names.is_empty()
        {
            let items = names
                .iter()
                .take(10)
                .map(|n| {
                    if Some(n) == preferred.as_ref() {
                        format!("- `{n}` (registered default)")
                    } else {
                        format!("- `{n}`")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            return Ok(Some(markdown_hover(
                format!("**Possible templates ({})**\n\n{items}", names.len()),
                None,
            )));
        }
        if let Some(hover) = self.struct_extension_hover(request) {
            return Ok(append_twig_documentation(Some(hover), &documentation));
        }
        if let Some(hover) = self.name_hover(ctx, request, node)? {
            return Ok(append_twig_documentation(Some(hover), &documentation));
        }
        match self.icon_hover(request, node) {
            Ok(None) => {}
            result => return result.map(|hover| append_twig_documentation(hover, &documentation)),
        }
        if !documentation.is_empty() {
            let Some(line_index) = request.line_index() else {
                return Ok(None);
            };
            return Ok(Some(markdown_hover(
                documentation,
                Some(hover_protocol_range(
                    node.range_trimmed_trivia(),
                    line_index,
                )),
            )));
        }
        Ok(None)
    }
}
