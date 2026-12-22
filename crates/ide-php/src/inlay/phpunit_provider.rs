//! Labels values yielded by a PHPUnit data-provider method with the matching
//! test method's parameter names.

use std::collections::{HashMap, HashSet};

use swlsp_language::LanguageId;
use swlsp_lsp::{Context, InlayHintProvider, InlayHintRequest, ProviderResult};
use swlsp_lsp_protocol::{self as protocol, InlayHintKind};
use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::{PHP_ARRAY, PHP_YIELD_EXPRESSION};
use swlsp_php::PhpIndex;
use swlsp_php_semantic::{Document, SymbolKind};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use crate::inlay::{inlay_hint_byte_range, line_position, position};

pub struct PhpUnitProviderProvider {
    php: Option<PhpIndex>,
}

impl PhpUnitProviderProvider {
    pub fn new(php: Option<PhpIndex>) -> Self {
        Self { php }
    }
}

struct Contract {
    test_method: String,
    parameters: Vec<String>,
    position: u32,
}

impl InlayHintProvider for PhpUnitProviderProvider {
    fn get_inlay_hints(
        &self,
        ctx: &Context,
        request: &InlayHintRequest,
    ) -> ProviderResult<Vec<protocol::InlayHint>> {
        let Some(php) = self.php.as_ref() else {
            return Ok(Vec::new());
        };
        let document = &request.document;
        if ctx.is_cancelled() || document.language != Some(LanguageId::Php) {
            return Ok(Vec::new());
        }
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        let Ok(Some(state)) = swlsp_lsp_phpanalysis::for_document(php, document) else {
            return Ok(Vec::new());
        };
        let (range_start, range_end) = inlay_hint_byte_range(document, request.params.range);
        let mut result = Vec::new();
        let providers = phpunit_provider_contracts(&state.document, &root);
        if providers.is_empty() {
            return Ok(result);
        }
        for symbol in &state.document.symbols {
            if ctx.is_cancelled() {
                return Ok(result);
            }
            if symbol.kind != SymbolKind::Method {
                continue;
            }
            let Some(contract) = providers.get(symbol.id.as_str()) else {
                continue;
            };
            let Some(method) = root
                .token_at(symbol.selection_range.start())
                .and_then(|t| t.parent())
                .and_then(|n| phpquery::method_at(&n))
            else {
                continue;
            };
            for yield_node in phpquery::nodes(&method, &[PHP_YIELD_EXPRESSION]) {
                if ctx.is_cancelled() {
                    return Ok(result);
                }
                if phpquery::function_like_at(&yield_node).as_ref() != Some(&method) {
                    continue;
                }
                let arrays = phpquery::nodes(&yield_node, &[PHP_ARRAY]);
                let Some(array) = arrays.first() else {
                    continue;
                };
                if phpquery::function_like_at(array).as_ref() != Some(&method) {
                    continue;
                }
                for (index, item) in phpquery::array_items(array).into_iter().enumerate() {
                    let Some(parameter) = contract.parameters.get(index) else {
                        break;
                    };
                    let value = phpquery::array_item_value(&item).unwrap_or(item);
                    let offset = u32::from(value.range_trimmed_trivia().start());
                    if offset < range_start || offset > range_end {
                        continue;
                    }
                    let (test_line, _) = document.line_index().position_utf16(contract.position);
                    let part = protocol::InlayHintLabelPart {
                        value: format!("{parameter}:"),
                        tooltip: format!("Parameter of {}()", contract.test_method),
                        location: Some(protocol::Location {
                            uri: document.uri.clone(),
                            range: protocol::Range {
                                start: line_position(test_line),
                                end: line_position(test_line),
                            },
                        }),
                        command: None,
                    };
                    result.push(protocol::InlayHint {
                        position: position(document, offset),
                        label: protocol::InlayHintLabel::Parts(vec![part]),
                        kind: Some(InlayHintKind::PARAMETER),
                        tooltip: format!("PHPUnit data provider for {}()", contract.test_method),
                        padding_right: true,
                        ..Default::default()
                    });
                }
            }
        }
        Ok(result)
    }
}

fn phpunit_provider_contracts(document: &Document, root: &SyntaxNode) -> HashMap<String, Contract> {
    let mut result: HashMap<String, Contract> = HashMap::new();
    let mut conflicts = HashSet::new();
    for reference in &document.references {
        if !reference.origin.is_data_provider() || reference.resolved.is_empty() {
            continue;
        }
        let Some(method) = root
            .token_at(reference.range.start())
            .and_then(|token| token.parent())
            .and_then(|node| phpquery::method_at(&node))
        else {
            continue;
        };
        let parameters: Vec<_> = phpquery::parameters(&method)
            .map(|p| phpquery::parameter_name(&p))
            .filter(|s| !s.is_empty())
            .collect();
        if parameters.is_empty() {
            continue;
        }
        let key = reference.resolved.as_str();
        if let Some(existing) = result.get(key)
            && existing.parameters != parameters
        {
            result.remove(key);
            conflicts.insert(key);
        } else if !conflicts.contains(key) {
            result.entry(key.to_owned()).or_insert_with(|| Contract {
                test_method: phpquery::method_name(&method),
                parameters,
                position: method.range_trimmed_trivia().start().into(),
            });
        }
    }
    result
}
