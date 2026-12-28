//! The parameters and the comment of an SCSS mixin or function.

use std::fmt::Write as _;
use std::sync::Arc;

use swlsp_lsp::{Context, HoverProvider, HoverRequest, ProviderResult};
use swlsp_lsp_protocol as protocol;
use swlsp_style::{Callable, CallableKind, Index};
use swlsp_uriutil::filepath;

use crate::callables::DocumentCallables;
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
    let parameters: Vec<String> = definition
        .parameters
        .iter()
        .map(|parameter| {
            let name = &parameter.name;
            match (parameter.rest, parameter.has_default) {
                (true, _) => format!("${name}..."),
                (false, true) => format!("${name}: {}", parameter.default),
                (false, false) => format!("${name}"),
            }
        })
        .collect();
    let head = format!("{keyword} {}", definition.name);
    let line = format!("{head}({})", parameters.join(", "));
    if line.chars().count() <= MAX_LINE {
        return line;
    }
    format!("{head}(\n  {}\n)", parameters.join(",\n  "))
}

/// The comment with its line breaks and indentation, which Markdown would
/// drop, and without markup other than inline code.
fn comment_markdown(comment: &str) -> String {
    let mut result = String::new();
    for (index, line) in comment.lines().enumerate() {
        if index > 0 {
            result.push_str("  \n");
        }
        let text = line.trim_start_matches(' ');
        result.extend(std::iter::repeat_n('\u{a0}', line.len() - text.len()));
        if text.is_empty() {
            result.push('\u{a0}');
        }
        let mut in_code = false;
        for (position, char) in text.char_indices() {
            if char == '`' {
                // An unpaired one opens no code.
                in_code = !in_code && text[position + 1..].contains('`');
            } else if !in_code
                && (matches!(char, '<' | '*' | '_' | '[' | '\\' | '~')
                    || (position == 0 && matches!(char, '#' | '>' | '-' | '+' | '=')))
            {
                result.push('\\');
            }
            result.push(char);
        }
    }
    result
}
