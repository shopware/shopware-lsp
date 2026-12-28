//! Class and placeholder names after `@extend`.

use std::collections::BTreeMap;
use std::sync::Arc;

use swlsp_lsp::{CompletionProvider, CompletionRequest, Context};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_scss::syntax::{TK_AT_KEYWORD, TK_IDENTIFIER};
use swlsp_style::{Index, class_declarations, shares_style_area};
use swlsp_syntax::{SyntaxNode, SyntaxToken, TextRange, TextSize};
use swlsp_textutil::eq_ignore_case;
use swlsp_uriutil::filepath;

use crate::completion::common::{lower_ext, protocol_range, text_edit};
use crate::completion::component_util::kind;
use crate::modules::is_same_file;

pub struct ExtendCompletionProvider {
    index: Option<Arc<Index>>,
}

impl ExtendCompletionProvider {
    pub fn new(index: Option<Arc<Index>>) -> Self {
        Self { index }
    }
}

impl CompletionProvider for ExtendCompletionProvider {
    fn get_completions(
        &self,
        ctx: &Context,
        request: &CompletionRequest,
    ) -> Vec<protocol::CompletionItem> {
        let (Some(index), Some(root), Some(lines)) =
            (&self.index, &request.root, request.line_index())
        else {
            return Vec::new();
        };
        let Ok(path) = swlsp_uriutil::path(&request.params.text_document.uri) else {
            return Vec::new();
        };
        if !matches!(lower_ext(&path).as_str(), ".scss" | ".vue") {
            return Vec::new();
        }
        let position = request.params.position;
        let offset = lines.offset_utf16(position.line, position.character);
        let Some((prefix, range)) = typed_selector(root, offset) else {
            return Vec::new();
        };
        let Ok(mut declarations) = index.all_declarations() else {
            return Vec::new();
        };
        declarations.retain(|declaration| {
            !is_same_file(&declaration.file, &path) && shares_style_area(&declaration.file, &path)
        });
        let own = class_declarations(&path, root);
        // The open document comes first, so its own declaration is named.
        let mut offered: BTreeMap<String, String> = BTreeMap::new();
        for declaration in own.into_iter().chain(declarations) {
            if ctx.is_cancelled() {
                return Vec::new();
            }
            let label = if declaration.name.starts_with('%') {
                declaration.name
            } else {
                format!(".{}", escaped(&declaration.name))
            };
            if label.starts_with(prefix) {
                offered.entry(label).or_insert(declaration.file);
            }
        }
        let range = protocol_range(range, lines);
        offered
            .into_iter()
            .map(|(label, file)| protocol::CompletionItem {
                kind: kind(protocol::CompletionItemKind::CLASS),
                detail: filepath::base(&file).to_owned(),
                text_edit: Some(text_edit(range, label.clone())),
                label,
                ..Default::default()
            })
            .collect()
    }

    fn trigger_characters(&self) -> Vec<String> {
        [".", "%"].map(String::from).to_vec()
    }
}

/// The `.` or `%` the selector at `offset` starts with, empty before it is
/// typed, and the part of the selector to replace.
fn typed_selector(root: &SyntaxNode, offset: u32) -> Option<(&'static str, TextRange)> {
    let offset = TextSize::from(offset);
    let mut before = root.token_at_offset(offset).left_biased()?;
    let mut end = offset;
    let mut has_name = false;
    if before.kind() == TK_IDENTIFIER {
        end = before.text_range().end();
        before = before.prev_token()?;
        has_name = true;
    }
    let mut start = offset;
    let mut prefix = "";
    if let Some(typed) = [".", "%"].into_iter().find(|typed| before.text() == *typed) {
        prefix = typed;
        start = before.text_range().start();
        before = before.prev_token()?;
    } else if has_name || (before.text_range().end() > offset && !before.kind().is_trivia()) {
        return None;
    }
    if !before.kind().is_trivia() {
        return None;
    }
    let previous = std::iter::successors(Some(before), SyntaxToken::prev_token)
        .find(|token| !token.kind().is_trivia())?;
    (previous.kind() == TK_AT_KEYWORD && eq_ignore_case(previous.text(), "@extend"))
        .then(|| (prefix, TextRange::new(start, end)))
}

/// A class name as a selector spells it: `sm:up` is `sm\:up`.
fn escaped(name: &str) -> String {
    let mut result = String::with_capacity(name.len());
    for char in name.chars() {
        if char.is_ascii() && !char.is_ascii_alphanumeric() && !matches!(char, '-' | '_') {
            result.push('\\');
        }
        result.push(char);
    }
    result
}
