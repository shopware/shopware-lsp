//! Code lenses that say where a class runs and open the whole chain.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;
use swlsp_ide::codelens::{by_position_title, cancelled, related_protocol_range};
use swlsp_lsp::{BoxError, CodeLensProvider, CodeLensRequest, Context, ProviderResult};
use swlsp_lsp_protocol as protocol;
use swlsp_php_semantic::{Flags, Symbol, SymbolKind};

use super::lookup::{Revision, RunOrderLookup};
use super::position::Position;
use super::provider::SHOW_RUN_ORDER_ACTION;

/// How many classes are remembered per workspace revision.
const REMEMBERED: usize = 256;

type Classes = HashMap<String, Arc<[Position]>>;

pub struct RunOrderCodeLensProvider {
    lookup: RunOrderLookup,
    positions: Mutex<(Revision, Classes)>,
}

impl RunOrderCodeLensProvider {
    pub(super) fn new(lookup: RunOrderLookup) -> Self {
        Self {
            lookup,
            positions: Mutex::default(),
        }
    }

    /// Editors ask for the lenses after every edit, the indexes change less.
    fn positions(&self, ctx: &Context, class: &str) -> Result<Arc<[Position]>, BoxError> {
        let revision = self.lookup.revision();
        {
            let mut cache = self
                .positions
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if cache.0 != revision || cache.1.len() >= REMEMBERED {
                *cache = (revision, Classes::new());
            }
            if let Some(positions) = cache.1.get(class) {
                return Ok(positions.clone());
            }
        }
        let positions: Arc<[Position]> = self.lookup.positions(ctx, class)?.into();
        let mut cache = self
            .positions
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if cache.0 == revision {
            cache.1.insert(class.to_owned(), positions.clone());
        }
        Ok(positions)
    }
}

impl CodeLensProvider for RunOrderCodeLensProvider {
    fn get_code_lenses(
        &self,
        ctx: &Context,
        request: &CodeLensRequest,
    ) -> ProviderResult<Vec<protocol::CodeLens>> {
        let uri = &request.params.text_document.uri;
        if !uri.to_ascii_lowercase().ends_with(".php") {
            return Ok(Vec::new());
        }
        let php = &self.lookup.targets.php;
        let semantic = match swlsp_lsp_phpanalysis::for_document(php, &request.document)? {
            Some(state) => Some(state.document.clone()),
            None => php
                .semantic_document(&swlsp_uriutil::path(uri)?)
                .map(Arc::new),
        };
        let symbols: &[Symbol] = semantic
            .as_deref()
            .map_or(&[], |document| document.symbols.as_slice());
        let lines = request.document.line_index();
        let mut result = Vec::new();
        for class in symbols {
            cancelled(ctx)?;
            if class.kind != SymbolKind::Class || class.flags.has(Flags::ABSTRACT) {
                continue;
            }
            for position in self.positions(ctx, &class.fully_qualified)?.iter() {
                let symbol = if position.method.is_empty() {
                    class
                } else {
                    // A listener inherited or renamed meanwhile has no place here.
                    let Some(method) = symbols.iter().find(|symbol| {
                        symbol.kind == SymbolKind::Method
                            && symbol.container == class.id
                            && symbol.name.eq_ignore_ascii_case(&position.method)
                    }) else {
                        continue;
                    };
                    method
                };
                result.push(protocol::CodeLens {
                    range: related_protocol_range(symbol.selection_range, lines),
                    command: Some(protocol::Command {
                        title: position.title.clone(),
                        command: SHOW_RUN_ORDER_ACTION.to_owned(),
                        arguments: vec![
                            Value::from(position.target.clone()),
                            Value::from(uri.clone()),
                        ],
                    }),
                    data: None,
                });
            }
        }
        result.sort_by(by_position_title);
        Ok(result)
    }

    fn resolve_code_lens(
        &self,
        _ctx: &Context,
        _lens: &protocol::CodeLens,
    ) -> ProviderResult<Option<protocol::CodeLens>> {
        Ok(None)
    }
}
