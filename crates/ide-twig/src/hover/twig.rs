//! Twig variable, global, PHP member, `sw_icon`, and documentation hover.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::Arc;

use swlsp_extension::ExtensionIndexer;
use swlsp_lsp::{Context, HoverProvider, HoverRequest, ProviderResult};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax::{TWIG_ACCESSOR, TWIG_LITERAL_NAME, TWIG_VAR};
use swlsp_php::PhpIndex;
use swlsp_php_semantic::{Flags, SymbolKind};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_theme::IconProvider;
use swlsp_twig::{LoopBinding, PhpAccessResolver, TwigIndexer};
use swlsp_uriutil::filepath;

use crate::hover::{
    hover_protocol_range, markdown_hover, rel_or, request_byte_range, request_uri,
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
                .map(|extensions| IconProvider::new(project_root.clone(), extensions)),
            project_root,
            php,
            twig,
        }
    }

    fn suggestion_resolver<'a, 'b>(
        &'a self,
        root: &SyntaxNode,
        slot: &'b mut Option<PhpAccessResolver<'a>>,
    ) -> &'b PhpAccessResolver<'a> {
        slot.get_or_insert_with(|| {
            PhpAccessResolver::for_suggestions(self.php.as_ref(), self.twig.as_deref())
                .for_document(root)
        })
    }

    fn php_member_hover<'a>(
        &'a self,
        request: &HoverRequest,
        node: &SyntaxNode,
        resolver_slot: &mut Option<PhpAccessResolver<'a>>,
    ) -> HoverResult {
        let (Some(root), Some(php)) = (request.root.as_ref(), self.php.as_ref()) else {
            return Ok(None);
        };
        let Some(name_node) = twigquery::closest_node_of_kind(node, &[TWIG_LITERAL_NAME]) else {
            return Ok(None);
        };
        let is_member = name_node.ancestors().skip(1).any(|current| {
            current.kind() == TWIG_ACCESSOR
                && swlsp_twig::accessor_member_name_node(&current).as_ref() == Some(&name_node)
        });
        if !is_member {
            return Ok(None);
        }
        let template_path = swlsp_uriutil::path(request_uri(request))?;
        let resolver = self.suggestion_resolver(root, resolver_slot);
        let Some((accessor, resolution)) =
            resolver.resolve_named_access(&template_path, root, &name_node)
        else {
            return Ok(None);
        };
        let mut sections = Vec::new();
        if let Some(member) = resolver.cms_config_member(&resolution.receiver, &resolution.name) {
            sections.push(config_hover(&member));
        } else if resolution.members.is_empty()
            && let Some((name, ty)) = resolver
                .array_keys(&resolution.receiver)
                .into_iter()
                .find(|(name, _)| name == &resolution.name)
        {
            let label = if resolver
                .translated_fields(&template_path, root, &accessor)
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
                resolver.cms_data_for_slot(&template_path, root, &accessor, &resolution.receiver)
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

    fn variable_hover<'a>(
        &'a self,
        request: &HoverRequest,
        node: &SyntaxNode,
        resolver_slot: &mut Option<PhpAccessResolver<'a>>,
    ) -> HoverResult {
        let Some(name_node) = twigquery::closest_node_of_kind(node, &[TWIG_LITERAL_NAME]) else {
            return Ok(None);
        };
        let Some(line_index) = request.line_index() else {
            return Ok(None);
        };
        let range = Some(hover_protocol_range(
            name_node.range_trimmed_trivia(),
            line_index,
        ));
        let name = name_node.text().to_string().trim().to_owned();
        let path = swlsp_uriutil::path(request_uri(request))?;
        if let Some(root) = request.root.as_ref()
            && let Some(binding) = LoopBinding::at(&name_node)
        {
            let resolver = self.suggestion_resolver(root, resolver_slot);
            let ty = binding.ty(resolver, &path, root);
            return Ok((!ty.is_unknown()).then(|| {
                markdown_hover(
                    format!("**Twig loop variable** `{name}`\n\nPHP type: `{ty}`"),
                    range,
                )
            }));
        }
        let mut declarations = None;
        if let Some(root) = request.root.as_ref() {
            let resolver = self.suggestion_resolver(root, resolver_slot);
            let assignments = resolver.assignments_at(root, &name_node);
            if !assignments.is_empty() {
                let ty = resolver.local_type(&path, root, &name_node);
                let mut description = if ty.is_unknown() {
                    format!("**Twig variable** `{name}`")
                } else {
                    format!("**Twig variable** `{name}` · `{ty}`")
                };
                for assignment in assignments.iter().take(4) {
                    if let Some(expr) = assignment.expression
                        && let Some(text) = request
                            .source()
                            .get(usize::from(expr.start())..usize::from(expr.end()))
                    {
                        let short: String = text.chars().take(160).collect();
                        description.push_str(&format!(
                            "\n\n```twig\n{name} = {}\n```",
                            short.replace('`', "ˋ")
                        ));
                    }
                }
                return Ok(Some(markdown_hover(description, range)));
            }
            let declared =
                declarations.get_or_insert_with(|| swlsp_twig::twig_type_declarations(root));
            if !declared.contains_key(&name)
                && let Some(ty) = resolver.inherited_variable(&path, root, &name_node)
            {
                return Ok(Some(markdown_hover(
                    format!("**Inherited Twig variable** `{name}` · `{ty}`"),
                    range,
                )));
            }
        }
        if twigquery::closest_node_of_kind(&name_node, &[TWIG_VAR]).is_none() {
            return Ok(None);
        }
        if let Some(accessor) = twigquery::closest_node_of_kind(&name_node, &[TWIG_ACCESSOR]) {
            let first = twigquery::iterate_nodes(&accessor, &[TWIG_LITERAL_NAME]).next();
            if first.as_ref() != Some(&name_node) {
                return Ok(None);
            }
        }
        if let Some(root) = request.root.as_ref()
            && let Some(declaration) = declarations
                .get_or_insert_with(|| swlsp_twig::twig_type_declarations(root))
                .get(&name)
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
        if let Some(php) = self.php.as_ref() {
            let names = self.twig.as_deref().map_or_else(
                || swlsp_twig::template_names(&path),
                |twig| twig.template_names(&path),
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
        let globals = twig.get_globals(&name)?;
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
    fn get_hover(&self, _ctx: &Context, request: &HoverRequest) -> HoverResult {
        if !request_uri(request).to_lowercase().ends_with(".twig") {
            return Ok(None);
        }
        let Some(node) = request.node.as_ref() else {
            return Ok(None);
        };
        let documentation = swlsp_twig::documentation_for_node(node);
        if let Some(twig) = self.twig.as_ref()
            && let Some(pattern) = swlsp_twig::include_pattern_at(node)
            && let Ok(names) = twig.matching_templates(&pattern)
            && !names.is_empty()
        {
            let items = names
                .iter()
                .take(10)
                .map(|n| format!("- `{n}`"))
                .collect::<Vec<_>>()
                .join("\n");
            return Ok(Some(markdown_hover(
                format!("**Possible templates ({})**\n\n{items}", names.len()),
                None,
            )));
        }
        let mut resolver = None;
        match self.php_member_hover(request, node, &mut resolver) {
            Ok(None) => {}
            result => return result.map(|hover| append_twig_documentation(hover, &documentation)),
        }
        match self.variable_hover(request, node, &mut resolver) {
            Ok(None) => {}
            result => return result.map(|hover| append_twig_documentation(hover, &documentation)),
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
