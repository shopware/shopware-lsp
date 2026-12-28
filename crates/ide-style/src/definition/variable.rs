use std::sync::Arc;

use swlsp_lsp::{Context, DefinitionRequest, GotoDefinitionProvider};
use swlsp_lsp_protocol as protocol;
use swlsp_style::{Index, VariableOccurrence, VariableOccurrenceKind};

use crate::definition::common::{ext_lower, request_offset, request_uri};
use crate::modules::{ModuleSource, location};
use crate::variables::{DocumentVariables, from_module};

/// Goes from an SCSS variable to its declaration. The theme domain answers
/// for the fields of a `theme.json`.
pub struct VariableDefinitionProvider {
    index: Option<Arc<Index>>,
}

impl VariableDefinitionProvider {
    pub fn new(index: Option<Arc<Index>>) -> Self {
        Self { index }
    }
}

impl GotoDefinitionProvider for VariableDefinitionProvider {
    fn get_definition(
        &self,
        _ctx: &Context,
        request: &DefinitionRequest,
    ) -> Vec<protocol::Location> {
        let (Some(index), Some(root), Some(lines), Some(offset)) = (
            &self.index,
            request.root.as_ref(),
            request.line_index(),
            request_offset(request),
        ) else {
            return Vec::new();
        };
        let Ok(path) = swlsp_uriutil::path(request_uri(request)) else {
            return Vec::new();
        };
        if !matches!(ext_lower(&path).as_str(), ".scss" | ".vue") {
            return Vec::new();
        }
        let variables = DocumentVariables::new(index, &path, root);
        let Some(variable) = variables.variable_at(offset) else {
            return Vec::new();
        };
        let targets: Vec<VariableOccurrence> = if variable.declares {
            // A declaration answers with itself, so that editors offer its
            // usages.
            vec![variable.occurrence.clone()]
        } else {
            match variables.source(&variable.target) {
                None => variables.local(&variable.target).0,
                Some(ModuleSource::BuiltIn) => Vec::new(),
                Some(source) => variables
                    .declarations(&variable.occurrence.name)
                    .map(|declarations| from_module(&source, declarations))
                    .unwrap_or_default(),
            }
        };
        targets
            .iter()
            .filter(|target| target.kind != VariableOccurrenceKind::ThemeConfig)
            .map(|target| {
                location(
                    &target.file,
                    target.range,
                    (target.start, target.end),
                    &path,
                    lines,
                )
            })
            .collect()
    }
}
