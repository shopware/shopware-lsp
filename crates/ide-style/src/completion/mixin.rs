//! Mixin names after `@include`.

use std::collections::BTreeMap;
use std::sync::Arc;

use swlsp_lsp::{CompletionProvider, CompletionRequest, Context};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_scss::syntax::{TK_AT_KEYWORD, TK_IDENTIFIER, TK_OPEN_PAREN};
use swlsp_style::{Index, MixinDefinition, normalize_variable_name};
use swlsp_syntax::{SyntaxNode, SyntaxToken, TextRange, TextSize};
use swlsp_textutil::eq_ignore_case;
use swlsp_uriutil::filepath;

use crate::completion::common::{lower_ext, protocol_range, text_edit};
use crate::completion::component_util::{kind, markdown, snippet};
use crate::mixins::DocumentMixins;

pub struct MixinCompletionProvider {
    index: Option<Arc<Index>>,
}

impl MixinCompletionProvider {
    pub fn new(index: Option<Arc<Index>>) -> Self {
        Self { index }
    }
}

impl CompletionProvider for MixinCompletionProvider {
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
        let Some(name) = name_at(root, offset) else {
            return Vec::new();
        };
        let mixins = DocumentMixins::new(index, &path, root);
        let Ok(definitions) = mixins.available(name.namespace.as_deref()) else {
            return Vec::new();
        };
        // The open document comes first, so its own mixin wins a shared name.
        let mut offered: BTreeMap<String, &MixinDefinition> = BTreeMap::new();
        for definition in &definitions {
            if ctx.is_cancelled() {
                return Vec::new();
            }
            offered
                .entry(normalize_variable_name(&definition.name))
                .or_insert(definition);
        }
        let range = protocol_range(name.range, lines);
        offered
            .into_values()
            .map(|definition| item(definition, range, name.has_arguments))
            .collect()
    }

    fn trigger_characters(&self) -> Vec<String> {
        vec![".".to_owned()]
    }
}

/// The mixin name being typed after `@include`.
struct TypedName {
    namespace: Option<String>,
    /// What the completed name replaces, empty before the first character.
    range: TextRange,
    /// Whether an argument list follows already.
    has_arguments: bool,
}

fn name_at(root: &SyntaxNode, offset: u32) -> Option<TypedName> {
    let offset = TextSize::from(offset);
    let mut before = root.token_at_offset(offset).left_biased()?;
    let mut range = TextRange::empty(offset);
    let mut has_arguments = false;
    if before.kind() == TK_IDENTIFIER {
        range = before.text_range();
        has_arguments = before
            .next_token()
            .is_some_and(|next| next.kind() == TK_OPEN_PAREN);
        before = before.prev_token()?;
    } else if before.text_range().end() > offset && !before.text().trim().is_empty() {
        // Inside another token, such as a comment.
        return None;
    }
    let mut namespace = None;
    if before.text() == "." {
        let module = before.prev_token()?;
        if module.kind() != TK_IDENTIFIER {
            return None;
        }
        namespace = Some(module.text().to_owned());
        before = module.prev_token()?;
    }
    // At least one space separates the name from the keyword.
    if !before.kind().is_trivia() {
        return None;
    }
    let keyword = previous_significant(before)?;
    (keyword.kind() == TK_AT_KEYWORD && eq_ignore_case(keyword.text(), "@include")).then_some(
        TypedName {
            namespace,
            range,
            has_arguments,
        },
    )
}

fn previous_significant(token: SyntaxToken) -> Option<SyntaxToken> {
    std::iter::successors(Some(token), SyntaxToken::prev_token)
        .find(|token| !token.kind().is_trivia())
}

fn item(
    definition: &MixinDefinition,
    range: protocol::Range,
    has_arguments: bool,
) -> protocol::CompletionItem {
    let required: Vec<String> = definition
        .parameters
        .iter()
        .filter(|parameter| !parameter.has_default && !parameter.rest)
        .enumerate()
        .map(|(index, parameter)| format!("${{{}:\\${}}}", index + 1, parameter.name))
        .collect();
    let mut item = protocol::CompletionItem {
        label: definition.name.clone(),
        kind: kind(protocol::CompletionItemKind::FUNCTION),
        detail: signature(definition),
        documentation: markdown(&format!(
            "Defined in `{}`",
            filepath::base(&definition.file)
        )),
        ..Default::default()
    };
    let mut text = definition.name.clone();
    if !has_arguments && !required.is_empty() {
        text = format!("{text}({})", required.join(", "));
        item.insert_text_format = snippet();
    }
    item.text_edit = Some(text_edit(range, text));
    item
}

/// `badge($color, $size: …, $rest...)`.
fn signature(definition: &MixinDefinition) -> String {
    let parameters: Vec<String> = definition
        .parameters
        .iter()
        .map(|parameter| {
            let suffix = match (parameter.rest, parameter.has_default) {
                (true, _) => "...",
                (false, true) => ": …",
                (false, false) => "",
            };
            format!("${}{suffix}", parameter.name)
        })
        .collect();
    format!("{}({})", definition.name, parameters.join(", "))
}
