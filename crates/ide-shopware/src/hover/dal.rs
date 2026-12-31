//! Shopware DAL entity and field hover in Administration JavaScript, PHP and app scripts.

use std::fmt::Write as _;
use std::sync::Arc;

use swlsp_language::LanguageId;
use swlsp_lsp::{Context, HoverProvider, HoverRequest, ProviderResult, effective_syntax_language};
use swlsp_lsp_protocol as protocol;
use swlsp_shopware_dal::Index;

use crate::dal_criteria::{CriteriaEntities, Fields};
use crate::hover::{
    escape_markdown, hover_protocol_range, lower_ext, markdown_hover, request_offset, request_uri,
};

pub struct DalHoverProvider {
    pub(crate) criteria: Option<CriteriaEntities>,
}

impl DalHoverProvider {
    pub fn new(index: Option<Arc<Index>>) -> Self {
        Self {
            criteria: index.map(CriteriaEntities::new),
        }
    }

    pub fn with_admin(mut self, admin: Option<Arc<swlsp_admin::AdminComponentIndexer>>) -> Self {
        if let Some(criteria) = &mut self.criteria {
            criteria.admin = admin;
        }
        self
    }

    fn script_hover(
        &self,
        ctx: &Context,
        request: &HoverRequest,
        offset: u32,
    ) -> Option<protocol::Hover> {
        let scripts = self.criteria.as_ref()?.scripts.as_ref()?;
        if let Some(lookup) = scripts.aggregation_at(ctx, request, offset) {
            let result = lookup.selected(request.source())?;
            return Some(markdown_hover(
                format!(
                    "**Shopware aggregation** `{}`\n\n`{}`",
                    result.kind, result.class
                ),
                Some(hover_protocol_range(lookup.range, request.line_index()?)),
            ));
        }
        self.criteria
            .as_ref()?
            .with_script_reference(ctx, request, offset, |reference, _| {
                Self::script_reference_hover(request, reference)
            })
    }

    fn script_reference_hover(
        request: &HoverRequest,
        reference: crate::dal_criteria::ScriptReference<'_>,
    ) -> Option<protocol::Hover> {
        let definition = reference.definition;
        let entity = escape_markdown(&definition.name);
        let (path, _, line) = reference.declaration();
        let mut markdown = if let Some(field) = reference.field {
            let kind = if field.association {
                "association"
            } else {
                "field"
            };
            let mut text = format!(
                "**Shopware DAL {kind}** `{entity}.{}`",
                escape_markdown(&field.name)
            );
            if let Some(target) = reference.target {
                let _ = write!(text, " → `{}`", escape_markdown(&target.name));
            }
            let _ = write!(text, "\n\n`{}`", escape_markdown(&field.type_));
            if field.stored && !field.storage_name.is_empty() && field.storage_name != field.name {
                let _ = write!(text, " · Column `{}`", escape_markdown(&field.storage_name));
            }
            text
        } else {
            format!("**Shopware DAL entity** `{entity}`")
        };
        let file = escape_markdown(swlsp_uriutil::filepath::base_name(path));
        let uri = swlsp_uriutil::file_uri(path);
        let class = escape_markdown(&definition.class);
        let _ = write!(markdown, "\n\n`{class}` · [`{file}:{line}`]({uri}#L{line})");
        Some(markdown_hover(
            markdown,
            Some(hover_protocol_range(reference.range, request.line_index()?)),
        ))
    }

    fn entity_hover(&self, index: &Index, name: &str) -> ProviderResult<Option<protocol::Hover>> {
        let mut definitions = index.definition(name)?;
        if definitions.is_empty() {
            return Ok(None);
        }
        definitions.sort_unstable_by(|left, right| {
            (
                &left.class,
                &left.file,
                left.line,
                &left.fully_qualified_class,
            )
                .cmp(&(
                    &right.class,
                    &right.file,
                    right.line,
                    &right.fully_qualified_class,
                ))
        });
        let sections: Vec<String> = definitions
            .iter()
            .map(|definition| {
                let mut section = format!(
                    "**Shopware DAL entity** `{}`\n\nPHP definition: `{}`.",
                    definition.name, definition.class
                );
                if !definition.fields.is_empty() {
                    let _ = write!(section, "\n\nIndexed fields: {}.", definition.fields.len());
                }
                section
            })
            .collect();
        Ok(Some(markdown_hover(sections.join("\n\n---\n\n"), None)))
    }
}

impl HoverProvider for DalHoverProvider {
    fn get_hover(
        &self,
        ctx: &Context,
        request: &HoverRequest,
    ) -> ProviderResult<Option<protocol::Hover>> {
        let Some(criteria) = self.criteria.as_ref() else {
            return Ok(None);
        };
        let Some(node) = request.node.as_ref() else {
            return Ok(None);
        };
        let Some(offset) = request_offset(request) else {
            return Ok(None);
        };
        let extension = lower_ext(request_uri(request));
        if extension == ".twig"
            && swlsp_uriutil::filepath::to_slash(request_uri(request))
                .contains("/Resources/scripts/")
        {
            if swlsp_shopware_dal::is_twig_entity_reference(node) {
                let name = swlsp_parser_twig::query::literal_string_at(node)
                    .and_then(|literal| swlsp_parser_twig::query::string_value(&literal))
                    .unwrap_or_default();
                return self.entity_hover(criteria.index(), &name);
            }
            return Ok(self.script_hover(ctx, request, offset));
        }
        if !matches!(extension.as_str(), ".js" | ".ts" | ".vue" | ".php") {
            return Ok(None);
        }
        if extension == ".vue"
            && effective_syntax_language(Some(LanguageId::Vue), Some(node))
                != Some(LanguageId::JavaScript)
        {
            return Ok(None);
        }
        if extension != ".php"
            && let Some(reference) = swlsp_shopware_dal::js_entity_reference_at(node)
        {
            return self.entity_hover(criteria.index(), &reference.name);
        }
        Ok(criteria
            .with_fields(ctx, request, offset, false, |site| {
                field_hover(ctx, request, site)
            })
            .flatten())
    }
}

fn field_hover(
    ctx: &Context,
    request: &HoverRequest,
    site: Fields<'_, '_>,
) -> Option<protocol::Hover> {
    let range = Some(hover_protocol_range(
        site.segment.range,
        request.line_index()?,
    ));
    let name = escape_markdown(site.segment.name);
    if let Some(definition) = site.entity_prefix() {
        return Some(markdown_hover(
            format!(
                "**Shopware DAL entity** `{name}`\n\nPHP definition: `{}`.",
                definition.class
            ),
            range,
        ));
    }
    let mut fields = site.matches(ctx).collect::<Vec<_>>();
    if fields.is_empty() {
        return None;
    }
    fields.sort_unstable_by_key(|(owner, field)| {
        (
            &owner.name,
            &field.type_,
            owner.field_file(field),
            field.line,
            &owner.class,
        )
    });
    let kind = if site.associations_only {
        "association"
    } else {
        "field"
    };
    let mut markdown = format!("**Shopware DAL {kind}** `{name}`");
    const LIMIT: usize = 12;
    for (definition, field) in fields.iter().take(LIMIT) {
        let _ = write!(
            markdown,
            "\n\n- `{}` — `{}` (`{}`)",
            definition.name, field.type_, definition.class
        );
        if let Some(deprecation) = &field.deprecated {
            let _ = write!(
                markdown,
                "\n  \n  **Deprecated** since {}, removed in {}.",
                deprecation.since_label(),
                deprecation.removed_in_label()
            );
            if !deprecation.replaced_by.is_empty() {
                let _ = write!(markdown, " Use `{}` instead.", deprecation.replaced_by);
            }
        }
    }
    if fields.len() > LIMIT {
        let _ = write!(
            markdown,
            "\n\n- …and {} more definitions",
            fields.len() - LIMIT
        );
    }
    Some(markdown_hover(markdown, range))
}
