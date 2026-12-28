//! The declared values of an SCSS variable.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::Arc;

use swlsp_lsp::{Context, HoverProvider, HoverRequest, ProviderResult};
use swlsp_lsp_protocol as protocol;
use swlsp_style::{Index, VariableOccurrence, normalize_variable_name};
use swlsp_uriutil::filepath;

use crate::hover::{lower_ext, markdown_hover, rel_or, request_byte_range, request_offset};
use crate::modules::{ModuleSource, is_same_file};
use crate::variables::{DocumentVariables, from_module};

/// How many declarations a hover lists.
const MAX_DECLARATIONS: usize = 5;
/// How many variables a value is followed through.
const MAX_ALIASES: usize = 10;

pub struct VariableHoverProvider {
    index: Option<Arc<Index>>,
    project_root: String,
}

impl VariableHoverProvider {
    pub fn new(project_root: impl Into<String>, index: Option<Arc<Index>>) -> Self {
        Self {
            index,
            project_root: project_root.into(),
        }
    }
}

impl HoverProvider for VariableHoverProvider {
    fn get_hover(
        &self,
        _ctx: &Context,
        request: &HoverRequest,
    ) -> ProviderResult<Option<protocol::Hover>> {
        let (Some(index), Some(root), Some(lines), Some(offset)) = (
            &self.index,
            &request.root,
            request.line_index(),
            request_offset(request),
        ) else {
            return Ok(None);
        };
        let Ok(path) = swlsp_uriutil::path(&request.params.text_document.uri) else {
            return Ok(None);
        };
        if !matches!(lower_ext(&path).as_str(), ".scss" | ".vue") {
            return Ok(None);
        }
        let variables = DocumentVariables::new(index, &path, root);
        let Some(variable) = variables.variable_at(offset) else {
            return Ok(None);
        };
        let source = variables.source(&variable.target);
        let declarations = match &source {
            None => variables.local(&variable.target).0,
            Some(ModuleSource::BuiltIn) => return Ok(None),
            Some(source) => from_module(source, variables.declarations(&variable.occurrence.name)?),
        };
        if declarations.is_empty() {
            return Ok(None);
        }
        let mut text = String::new();
        for declaration in declarations.iter().take(MAX_DECLARATIONS) {
            let line = if is_same_file(&declaration.file, &path) {
                lines.position(declaration.range.start).0
            } else {
                declaration.start.line
            };
            let _ = write!(text, "```scss\n${}", declaration.name);
            if !declaration.value.is_empty() {
                let _ = write!(text, ": {}", declaration.value);
            }
            text.push_str("\n```\n");
            // A local value may name other local variables.
            if source.is_some()
                && let Some(value) = resolved_value(&variables, &declaration.value)?
            {
                let _ = write!(text, "= `{value}`\n\n");
            }
            // Markdown would read the backslashes of a Windows path as escapes.
            let file = filepath::to_slash(&rel_or(&self.project_root, &declaration.file));
            let _ = write!(text, "<small>{file}:{}</small>\n\n", line + 1);
        }
        if declarations.len() > MAX_DECLARATIONS {
            let _ = write!(text, "and {} more", declarations.len() - MAX_DECLARATIONS);
        }
        Ok(Some(markdown_hover(
            text.trim_end().to_owned(),
            request_byte_range(request, Some(variable.occurrence.range.into())),
        )))
    }
}

/// What `value` stands for when it only names another variable. `None` when it
/// does not, or when that variable has several values.
fn resolved_value(
    variables: &DocumentVariables<'_>,
    value: &str,
) -> swlsp_store::Result<Option<String>> {
    let mut current = value.to_owned();
    for _ in 0..MAX_ALIASES {
        let Some(name) = variable_name(&current) else {
            return Ok((current != value).then_some(current));
        };
        let values: BTreeSet<String> = variables
            .declarations(name)?
            .into_iter()
            .map(|declaration: VariableOccurrence| declaration.value)
            .collect();
        let mut values = values.into_iter();
        match (values.next(), values.next()) {
            (Some(only), None) if !only.is_empty() => current = only,
            _ => return Ok(None),
        }
    }
    Ok(None)
}

/// The name in a value that is a single variable.
fn variable_name(value: &str) -> Option<&str> {
    let name = value.strip_prefix('$')?;
    (!name.is_empty()
        && normalize_variable_name(name)
            .chars()
            .all(|char| char == '-' || char.is_alphanumeric()))
    .then_some(name)
}
