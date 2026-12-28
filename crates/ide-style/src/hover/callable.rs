//! The parameters and the comment of an SCSS mixin or function.

use std::fmt::Write as _;
use std::sync::Arc;

use swlsp_lsp::{Context, HoverProvider, HoverRequest, ProviderResult};
use swlsp_lsp_protocol as protocol;
use swlsp_style::{Callable, CallableKind, Index};
use swlsp_uriutil::filepath;

use crate::callables::{DocumentCallables, comment_markdown, parameter_labels};
use crate::hover::{lower_ext, markdown_hover, rel_or, request_byte_range, request_offset};
use crate::modules::is_same_file;

/// How many definitions a hover lists.
const MAX_DEFINITIONS: usize = 5;
/// The longest signature that stays on one line.
const MAX_LINE: usize = 80;

pub struct CallableHoverProvider {
    index: Option<Arc<Index>>,
    project_root: String,
}

impl CallableHoverProvider {
    pub fn new(project_root: impl Into<String>, index: Option<Arc<Index>>) -> Self {
        Self {
            index,
            project_root: project_root.into(),
        }
    }
}

impl HoverProvider for CallableHoverProvider {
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
        let callables = DocumentCallables::new(index, &path, root);
        let (range, definitions) =
            match (callables.definition_at(offset), callables.call_at(offset)) {
                (Some(own), _) => (own.range, vec![own.clone()]),
                (None, Some(call)) => (call.usage.range, callables.targets(call)?),
                (None, None) => return Ok(None),
            };
        if definitions.is_empty() {
            return Ok(None);
        }
        let mut text = String::new();
        for definition in definitions.iter().take(MAX_DEFINITIONS) {
            let line = if is_same_file(&definition.file, &path) {
                lines.position(definition.range.start).0
            } else {
                definition.start.line
            };
            let _ = write!(text, "```scss\n{}\n```\n", signature(definition));
            if !definition.documentation.is_empty() {
                let _ = write!(text, "{}\n\n", comment_markdown(&definition.documentation));
            }
            // Markdown would read the backslashes of a Windows path as escapes.
            let file = filepath::to_slash(&rel_or(&self.project_root, &definition.file));
            let _ = write!(text, "<small>{file}:{}</small>\n\n", line + 1);
        }
        if definitions.len() > MAX_DEFINITIONS {
            let _ = write!(text, "and {} more", definitions.len() - MAX_DEFINITIONS);
        }
        Ok(Some(markdown_hover(
            text.trim_end().to_owned(),
            request_byte_range(request, Some(range.into())),
        )))
    }
}

/// `@mixin badge($color, $size: 1rem, $rest...)`, with a line for each
/// parameter when it is long.
fn signature(definition: &Callable) -> String {
    let keyword = match definition.kind {
        CallableKind::Mixin => "@mixin",
        CallableKind::Function => "@function",
    };
    let parameters = parameter_labels(definition);
    let head = format!("{keyword} {}", definition.name);
    let line = format!("{head}({})", parameters.join(", "));
    if line.chars().count() <= MAX_LINE {
        return line;
    }
    format!("{head}(\n  {}\n)", parameters.join(",\n  "))
}
