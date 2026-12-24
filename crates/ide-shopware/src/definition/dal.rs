use std::sync::Arc;

use swlsp_language::LanguageId;
use swlsp_lsp::{Context, DefinitionRequest, GotoDefinitionProvider};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_js::query as jsquery;
use swlsp_parser_twig::query as twigquery;
use swlsp_shopware_dal::{Definition, Index};
use swlsp_syntax::{LineIndex, TextRange};

use crate::dal_criteria::{CriteriaEntities, Fields};
use crate::definition::common::{
    ext_lower, file_range_location, line_location, protocol_range, request_offset, request_uri,
};

pub struct DalDefinitionProvider {
    pub(crate) criteria: Option<CriteriaEntities>,
}

impl DalDefinitionProvider {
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

    fn script_location(
        &self,
        ctx: &Context,
        request: &DefinitionRequest,
    ) -> Option<protocol::Location> {
        let scripts = self.criteria.as_ref()?.scripts.as_ref()?;
        let offset = request_offset(request)?;
        if let Some(lookup) = scripts.aggregation_at(ctx, request, offset) {
            let result = lookup.selected(request.source())?;
            return Some(protocol::Location {
                uri: request_uri(request).to_owned(),
                range: protocol_range(request.line_index()?, result.declaration),
            });
        }
        let criteria = scripts.at(ctx, request, offset)?;
        let reference = criteria.reference()?;
        let (path, range, line) = reference.declaration();
        Some(declaration_location(
            criteria.live_lines(path),
            path,
            range,
            line,
        ))
    }
}

fn declaration_location(
    live: Option<&LineIndex>,
    path: &str,
    range: TextRange,
    line: u32,
) -> protocol::Location {
    if let Some(lines) = live {
        return protocol::Location {
            uri: swlsp_uriutil::file_uri(path),
            range: protocol_range(lines, range),
        };
    }
    file_range_location(path, range).unwrap_or_else(|| line_location(path, line.into()))
}

fn definition_locations(definitions: &[Definition]) -> Vec<protocol::Location> {
    definitions
        .iter()
        .map(|definition| line_location(&definition.file, i64::from(definition.line)))
        .collect()
}

fn field_locations(ctx: &Context, site: Fields<'_, '_>) -> Vec<protocol::Location> {
    let location = |path: &str, range, line: u32| {
        let live = site.snapshot.live_lines(path);
        // An unscoped name can have hundreds of matches. Use their indexed
        // lines without reading each PHP source file.
        if site.owner().is_none() && live.is_none() {
            return line_location(path, line.into());
        }
        declaration_location(live, path, range, line)
    };
    if let Some(definition) = site.entity_prefix() {
        return vec![location(
            &definition.file,
            definition.name_range,
            definition.line,
        )];
    }
    site.matches(ctx)
        .map(|(definition, field)| location(definition.field_file(field), field.range, field.line))
        .collect()
}

impl GotoDefinitionProvider for DalDefinitionProvider {
    fn get_definition(
        &self,
        ctx: &Context,
        request: &DefinitionRequest,
    ) -> Vec<protocol::Location> {
        let (Some(criteria), Some(node)) = (&self.criteria, request.node.as_ref()) else {
            return Vec::new();
        };
        let uri = request_uri(request);
        match ext_lower(uri).as_str() {
            ".js" | ".ts" | ".vue" => {
                if uri.to_lowercase().ends_with(".vue")
                    && swlsp_lsp::effective_syntax_language(Some(LanguageId::Vue), Some(node))
                        != Some(LanguageId::JavaScript)
                {
                    return Vec::new();
                }
                if swlsp_shopware_dal::is_js_entity_reference(node) {
                    return criteria
                        .index()
                        .definition(&jsquery::string_value(node))
                        .map(|definitions| definition_locations(&definitions))
                        .unwrap_or_default();
                }
            }
            ".twig" => {
                if !swlsp_uriutil::filepath::to_slash(uri).contains("/Resources/scripts/") {
                    return Vec::new();
                }
                if !swlsp_shopware_dal::is_twig_entity_reference(node) {
                    return self.script_location(ctx, request).into_iter().collect();
                }
                let name = twigquery::literal_string_at(node)
                    .and_then(|literal| twigquery::string_value(&literal))
                    .unwrap_or_default();
                return criteria
                    .index()
                    .definition(&name)
                    .map(|definitions| definition_locations(&definitions))
                    .unwrap_or_default();
            }
            ".php" => {}
            _ => return Vec::new(),
        }
        request_offset(request)
            .and_then(|offset| {
                criteria.with_fields(ctx, request, offset, false, |site| {
                    field_locations(ctx, site)
                })
            })
            .unwrap_or_default()
    }
}
