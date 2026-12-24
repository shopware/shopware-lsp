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
            return Ok(None);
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
