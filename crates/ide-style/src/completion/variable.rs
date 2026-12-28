//! SCSS variable names after `$`.

use std::collections::BTreeMap;
use std::sync::Arc;

use swlsp_lsp::{CompletionProvider, CompletionRequest, Context};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_scss::query;
use swlsp_parser_scss::syntax::{
    SCSS_ARGUMENT_LIST, SCSS_AT_RULE, TK_AT_KEYWORD, TK_COMMA, TK_IDENTIFIER, TK_OPEN_PAREN,
};
use swlsp_style::{Index, VariableOccurrenceKind, VariableTarget, normalize_variable_name};
use swlsp_syntax::{SyntaxNodeExt, SyntaxToken};
use swlsp_uriutil::filepath;

use crate::completion::common::{lower_ext, protocol_range, text_edit};
use crate::completion::component_util::{kind, markdown};
use crate::variables::DocumentVariables;

/// Completes the variables a stylesheet can use. The theme domain offers the
/// fields of a `theme.json`.
pub struct VariableCompletionProvider {
    index: Option<Arc<Index>>,
}

impl VariableCompletionProvider {
    pub fn new(index: Option<Arc<Index>>) -> Self {
        Self { index }
    }
}

impl CompletionProvider for VariableCompletionProvider {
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
        let Some(typed) = query::typed_variable(root, offset.into()) else {
            return Vec::new();
        };
        let Some(namespace) = namespace(&typed) else {
            return Vec::new();
        };
        if names_binding(&typed) {
            return Vec::new();
        }
        let variables = DocumentVariables::new(index, &path, root);
        let Ok(declarations) = variables.available(namespace.as_deref(), offset) else {
            return Vec::new();
        };
        let mut offered: BTreeMap<String, Option<Offer>> = BTreeMap::new();
        for declaration in declarations {
            if ctx.is_cancelled() {
                return Vec::new();
            }
            let name = normalize_variable_name(&declaration.name);
            if declaration.kind == VariableOccurrenceKind::ThemeConfig {
                offered.insert(name, None);
            } else {
                offered.entry(name).or_insert_with(|| {
                    let file = filepath::base(&declaration.file);
                    Some(Offer {
                        documentation: format!("Defined in `{file}`"),
                        name: declaration.name,
                        value: declaration.value,
                    })
                });
            }
        }
        if namespace.is_none() {
            // The inner of two variables of one name comes last and wins.
            let resolution = &variables.resolution;
            for (id, local) in resolution.locals.iter().enumerate() {
                if local.is_visible_at(typed.text_range().start().into()) {
                    offered.insert(
                        normalize_variable_name(&local.name),
                        Some(Offer {
                            name: local.name.clone(),
                            value: resolution
                                .variables
                                .iter()
                                .find(|variable| {
                                    variable.declares
                                        && variable.target == VariableTarget::Local(id)
                                })
                                .map(|variable| variable.occurrence.value.clone())
                                .unwrap_or_default(),
                            documentation: "Local variable".to_owned(),
                        }),
                    );
                }
            }
        }
        let range = protocol_range(typed.text_range(), lines);
        offered
            .into_values()
            .flatten()
            .map(|offer| protocol::CompletionItem {
                label: format!("${}", offer.name),
                detail: offer.value,
                kind: kind(protocol::CompletionItemKind::VARIABLE),
                documentation: markdown(&offer.documentation),
                text_edit: Some(text_edit(range, format!("${}", offer.name))),
                ..Default::default()
            })
            .collect()
    }

    fn trigger_characters(&self) -> Vec<String> {
        vec!["$".to_owned()]
    }
}

/// A variable to complete.
struct Offer {
    name: String,
    value: String,
    documentation: String,
}

/// The `@use` namespace in front of the typed variable, if any; `None` when
/// only a dot is there.
fn namespace(typed: &SyntaxToken) -> Option<Option<String>> {
    let Some(dot) = typed.prev_token().filter(|token| token.text() == ".") else {
        return Some(None);
    };
    dot.prev_token()
        .filter(|token| token.kind() == TK_IDENTIFIER)
        .map(|token| Some(token.text().to_owned()))
}

/// Whether `typed` names a new parameter or loop variable, which is the
/// author's to choose.
fn names_binding(typed: &SyntaxToken) -> bool {
    let previous = std::iter::successors(typed.prev_token(), SyntaxToken::prev_token)
        .find(|token| !token.kind().is_trivia());
    let Some(previous) = previous else {
        return false;
    };
    if previous.kind() == TK_AT_KEYWORD {
        return matches!(previous.text(), "@each" | "@for");
    }
    // `@mixin name($` or `@mixin name($a, $`, but not a default value.
    if !matches!(previous.kind(), TK_OPEN_PAREN | TK_COMMA) {
        return false;
    }
    let list = previous
        .parent()
        .filter(|list| list.kind() == SCSS_ARGUMENT_LIST);
    list.and_then(|list| list.parent())
        .and_then(|call| call.parent())
        .filter(|rule| rule.kind() == SCSS_AT_RULE)
        .and_then(|rule| rule.child_token_of_kind(TK_AT_KEYWORD))
        .is_some_and(|keyword| matches!(keyword.text(), "@mixin" | "@function"))
}
