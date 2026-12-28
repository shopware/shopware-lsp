//! Mixin names after `@include`, and function names in values.

use std::collections::BTreeMap;
use std::sync::Arc;

use swlsp_lsp::{CompletionProvider, CompletionRequest, Context};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_scss::syntax::{
    SCSS_ARGUMENT, SCSS_ARGUMENT_LIST, SCSS_AT_RULE, SCSS_BLOCK, SCSS_DECLARATION,
    SCSS_INTERPOLATION, SCSS_PARENTHESIZED, SCSS_RULE, SCSS_VARIABLE_DECLARATION, TK_AT_KEYWORD,
    TK_CLOSE_BRACE, TK_CLOSE_PAREN, TK_COLON, TK_COMMA, TK_IDENTIFIER, TK_INTERPOLATION_OPEN,
    TK_OPEN_BRACE, TK_OPEN_BRACKET, TK_OPEN_PAREN, TK_OPERATOR, TK_SEMICOLON,
};
use swlsp_style::{Callable, CallableKind, Index, normalize_variable_name};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, SyntaxToken, TextRange, TextSize};
use swlsp_textutil::eq_ignore_case;
use swlsp_uriutil::filepath;

use crate::callables::DocumentCallables;
use crate::completion::common::{lower_ext, protocol_range, text_edit};
use crate::completion::component_util::{kind, markdown, snippet};

pub struct CallableCompletionProvider {
    index: Option<Arc<Index>>,
}

impl CallableCompletionProvider {
    pub fn new(index: Option<Arc<Index>>) -> Self {
        Self { index }
    }
}

impl CompletionProvider for CallableCompletionProvider {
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
        let Some(typed) = typed_name(root, offset) else {
            return Vec::new();
        };
        let callables = DocumentCallables::new(index, &path, root);
        let Ok(definitions) = callables.available(typed.kind, typed.namespace.as_deref()) else {
            return Vec::new();
        };
        // The open document comes first, so its own definition wins a shared name.
        let mut offered: BTreeMap<String, &Callable> = BTreeMap::new();
        for definition in &definitions {
            if ctx.is_cancelled() {
                return Vec::new();
            }
            offered
                .entry(normalize_variable_name(&definition.name))
                .or_insert(definition);
        }
        let range = protocol_range(typed.range, lines);
        offered
            .into_values()
            .map(|definition| item(definition, range, typed.has_arguments))
            .collect()
    }

    fn trigger_characters(&self) -> Vec<String> {
        vec![".".to_owned()]
    }
}

/// The mixin or function name being typed.
struct TypedName {
    kind: CallableKind,
    namespace: Option<String>,
    /// What the completed name replaces, empty before the first character.
    range: TextRange,
    /// Whether an argument list follows already.
    has_arguments: bool,
}

fn typed_name(root: &SyntaxNode, offset: u32) -> Option<TypedName> {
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
    } else if !before.text().trim().is_empty()
        && (before.text_range().end() > offset || before.kind().is_trivia())
    {
        // Inside another token or at the end of a comment.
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
    let separated = before.kind().is_trivia();
    let previous = previous_significant(before)?;
    // At least one space separates a mixin's name from the keyword.
    let kind = if previous.kind() == TK_AT_KEYWORD && eq_ignore_case(previous.text(), "@include") {
        separated.then_some(CallableKind::Mixin)?
    } else if (separated || can_precede_name(&previous)) && takes_value(&previous) {
        CallableKind::Function
    } else {
        return None;
    };
    Some(TypedName {
        kind,
        namespace,
        range,
        has_arguments,
    })
}

/// Whether a name can start directly behind `token`: `(name`, `1+name`, but
/// not `!name` or `#name`.
fn can_precede_name(token: &SyntaxToken) -> bool {
    match token.kind() {
        TK_OPEN_PAREN | TK_OPEN_BRACKET | TK_COMMA | TK_COLON | TK_INTERPOLATION_OPEN => true,
        TK_OPERATOR => !matches!(token.text(), "!" | "$" | "@" | "%" | "&" | "~"),
        _ => false,
    }
}

/// Whether what follows `previous` is part of a value Sass evaluates.
fn takes_value(previous: &SyntaxToken) -> bool {
    if matches!(
        previous.kind(),
        TK_SEMICOLON | TK_OPEN_BRACE | TK_CLOSE_BRACE
    ) {
        return false;
    }
    let start = previous.text_range().start();
    let follows_colon = |node: &SyntaxNode| {
        node.child_token_of_kind(TK_COLON)
            .is_some_and(|colon| colon.text_range().start() <= start)
    };
    let mut in_parentheses = false;
    let mut in_named_argument = false;
    for node in previous.parent_ancestors() {
        match node.kind() {
            SCSS_INTERPOLATION => return true,
            SCSS_DECLARATION | SCSS_VARIABLE_DECLARATION => return follows_colon(&node),
            SCSS_ARGUMENT => in_named_argument |= follows_colon(&node),
            SCSS_ARGUMENT_LIST | SCSS_PARENTHESIZED => {
                in_parentheses |=
                    previous.kind() != TK_CLOSE_PAREN || previous.parent().as_ref() != Some(&node);
            }
            SCSS_AT_RULE => {
                let keyword = node.child_token_of_kind(TK_AT_KEYWORD);
                let keyword = keyword.map(|token| token.text().to_ascii_lowercase());
                return match keyword.as_deref() {
                    Some(
                        "@return" | "@if" | "@else" | "@while" | "@each" | "@for" | "@debug"
                        | "@warn" | "@error",
                    ) => true,
                    Some("@include" | "@media") => in_parentheses,
                    // The default value of a parameter.
                    Some("@mixin" | "@function") => in_named_argument,
                    _ => false,
                };
            }
            SCSS_RULE | SCSS_BLOCK => return false,
            _ => {}
        }
    }
    false
}

fn previous_significant(token: SyntaxToken) -> Option<SyntaxToken> {
    std::iter::successors(Some(token), SyntaxToken::prev_token)
        .find(|token| !token.kind().is_trivia())
}

fn item(
    definition: &Callable,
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
    } else if !has_arguments && definition.kind == CallableKind::Function {
        // Without parentheses the name is plain text.
        text.push_str("($0)");
        item.insert_text_format = snippet();
    }
    item.text_edit = Some(text_edit(range, text));
    item
}

/// `badge($color, $size: …, $rest...)`.
fn signature(definition: &Callable) -> String {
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
