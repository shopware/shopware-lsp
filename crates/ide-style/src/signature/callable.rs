//! The parameters of a mixin or function while its arguments are typed.

use std::sync::Arc;

use swlsp_ide::hover::markdown;
use swlsp_lsp::{Context, ProviderResult, SignatureHelpProvider, SignatureHelpRequest};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_scss::syntax::{
    TK_CLOSE_BRACE, TK_CLOSE_BRACKET, TK_CLOSE_PAREN, TK_COLON, TK_COMMA, TK_IDENTIFIER,
    TK_INTERPOLATION_OPEN, TK_OPEN_BRACE, TK_OPEN_BRACKET, TK_OPEN_PAREN, TK_SEMICOLON,
    TK_VARIABLE,
};
use swlsp_style::{Callable, Index, normalize_variable_name};
use swlsp_syntax::{SyntaxNode, SyntaxToken, TextSize};
use swlsp_uriutil::filepath;

use crate::callables::{DocumentCallables, comment_markdown, parameter_labels};

pub struct CallableSignatureProvider {
    index: Option<Arc<Index>>,
}

impl CallableSignatureProvider {
    pub fn new(index: Option<Arc<Index>>) -> Self {
        Self { index }
    }
}

impl SignatureHelpProvider for CallableSignatureProvider {
    fn get_signature_help(
        &self,
        _ctx: &Context,
        request: &SignatureHelpRequest,
    ) -> ProviderResult<Option<protocol::SignatureHelp>> {
        let (Some(index), Some(root), Some(lines)) =
            (&self.index, &request.root, request.line_index())
        else {
            return Ok(None);
        };
        let Ok(path) = swlsp_uriutil::path(&request.params.text_document.uri) else {
            return Ok(None);
        };
        if !matches!(
            filepath::ext(&path).to_lowercase().as_str(),
            ".scss" | ".vue"
        ) {
            return Ok(None);
        }
        let position = request.params.position;
        let offset = lines.offset_utf16(position.line, position.character);
        let lists = argument_lists_at(root, offset);
        if lists.is_empty() {
            return Ok(None);
        }
        let callables = DocumentCallables::new(index, &path, root);
        for list in lists {
            let name = list.name.text_range();
            let call = callables
                .analysis
                .calls
                .iter()
                .find(|call| call.usage.range.start == u32::from(name.start()));
            // A CSS function in the arguments, such as `calc(…)`, leaves the
            // help to the call around it.
            let Some(call) = call else {
                continue;
            };
            let targets = callables.targets(call)?;
            if !targets.is_empty() {
                return Ok(Some(signature_help(&targets, &list.argument)));
            }
        }
        Ok(None)
    }
}

/// An argument list around the cursor.
struct ArgumentList {
    /// The name in front of it.
    name: SyntaxToken,
    argument: Argument,
}

/// The argument at the cursor.
struct Argument {
    position: usize,
    /// The name of a named argument (`$size: …`), without the `$`.
    name: Option<String>,
}

/// The argument lists open at `offset`, the innermost first.
///
/// It reads the tokens in front of the cursor instead of the tree, in which
/// an unfinished list takes in the code that follows.
fn argument_lists_at(root: &SyntaxNode, offset: u32) -> Vec<ArgumentList> {
    let mut result = Vec::new();
    let mut token = root
        .token_at_offset(TextSize::from(offset))
        .left_biased()
        .filter(|token| token.text_range().start() < TextSize::from(offset));
    // Where the argument at the cursor starts, once known, and the commas
    // passed in the current list.
    let mut start: Option<SyntaxToken> = None;
    let mut commas = 0;
    // The closing brackets passed whose opening one is still to come.
    let mut closed = 0usize;
    while let Some(current) = token {
        token = current.prev_token();
        match current.kind() {
            TK_CLOSE_PAREN | TK_CLOSE_BRACKET | TK_CLOSE_BRACE => closed += 1,
            TK_OPEN_PAREN | TK_OPEN_BRACKET | TK_INTERPOLATION_OPEN if closed > 0 => closed -= 1,
            // The start of a block, or the end of the previous statement.
            TK_OPEN_BRACE | TK_SEMICOLON => break,
            TK_COMMA if closed == 0 => {
                commas += 1;
                start.get_or_insert(current);
            }
            TK_OPEN_PAREN => {
                if let Some(name) = token.clone().filter(|name| name.kind() == TK_IDENTIFIER) {
                    result.push(ArgumentList {
                        name,
                        argument: Argument {
                            position: commas,
                            name: argument_name(start.as_ref().unwrap_or(&current)),
                        },
                    });
                }
                start = None;
                commas = 0;
            }
            TK_OPEN_BRACKET | TK_INTERPOLATION_OPEN => {
                start = None;
                commas = 0;
            }
            _ => {}
        }
    }
    result
}

/// The name of the named argument that follows `delimiter`.
fn argument_name(delimiter: &SyntaxToken) -> Option<String> {
    let mut tokens = std::iter::successors(delimiter.next_token(), SyntaxToken::next_token)
        .filter(|token| !token.kind().is_trivia());
    let name = tokens.next().filter(|token| token.kind() == TK_VARIABLE)?;
    tokens.next().filter(|token| token.kind() == TK_COLON)?;
    Some(normalize_variable_name(name.text()))
}

fn signature_help(targets: &[Callable], argument: &Argument) -> protocol::SignatureHelp {
    let mut result = protocol::SignatureHelp::default();
    let mut fitting = None;
    for target in targets {
        let labels = parameter_labels(target);
        let label = format!("{}({})", target.name, labels.join(", "));
        if result
            .signatures
            .iter()
            .any(|signature| signature.label == label)
        {
            continue;
        }
        let active = active_parameter(target, argument);
        if active < labels.len() {
            fitting.get_or_insert(result.signatures.len());
        }
        result.signatures.push(protocol::SignatureInformation {
            label,
            documentation: (!target.documentation.is_empty())
                .then(|| markdown(comment_markdown(&target.documentation))),
            parameters: labels
                .into_iter()
                .map(|label| protocol::ParameterInformation {
                    label,
                    ..Default::default()
                })
                .collect(),
            active_parameter: active as i32,
        });
    }
    // Of several definitions, one that takes the argument.
    let shown = fitting.unwrap_or(0);
    result.active_signature = shown as i32;
    result.active_parameter = result.signatures[shown].active_parameter;
    result
}

/// The parameter `argument` is for, one past the last when there is none.
fn active_parameter(target: &Callable, argument: &Argument) -> usize {
    let parameters = &target.parameters;
    let index = match &argument.name {
        Some(name) => parameters
            .iter()
            .position(|parameter| normalize_variable_name(&parameter.name) == *name),
        None => Some(argument.position).filter(|position| *position < parameters.len()),
    };
    index
        .or_else(|| parameters.iter().position(|parameter| parameter.rest))
        .unwrap_or(parameters.len())
}
