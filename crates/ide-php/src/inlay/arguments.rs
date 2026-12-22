//! Call-site hints for positional arguments of resolved PHP invocations.

use std::collections::HashMap;
use std::sync::Arc;

use swlsp_language::LanguageId;
use swlsp_lsp::{
    Context, InlayHintProvider, InlayHintRequest, ProviderResult, TextDocument, WeakServer,
};
use swlsp_lsp_phpanalysis::State;
use swlsp_lsp_phpsemantic::{callee_name, invocation_targets};
use swlsp_lsp_protocol::{InlayHint, InlayHintKind, InlayHintLabel};
use swlsp_parser_php::{query, syntax::*};
use swlsp_php::PhpIndex;
use swlsp_php_semantic::{Flags, NameKind, Parameter, Reference, Symbol, SymbolKind};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, rowan::WalkEvent};

use super::{inlay_hint_byte_range, position};

pub(crate) struct ArgumentHints {
    pub php: PhpIndex,
    pub server: WeakServer,
}

type TargetCache<'a> = HashMap<(&'a str, bool), Option<Arc<Symbol>>>;

struct CallHints<'a> {
    doc: &'a TextDocument,
    state: &'a State,
    visible: TextRange,
    closures: bool,
    names: bool,
    references: bool,
    bound_references: Option<HashMap<TextRange, &'a Reference>>,
    target_cache: TargetCache<'a>,
}

impl InlayHintProvider for ArgumentHints {
    fn get_inlay_hints(
        &self,
        ctx: &Context,
        request: &InlayHintRequest,
    ) -> ProviderResult<Vec<InlayHint>> {
        let doc = &request.document;
        if doc.language != Some(LanguageId::Php) || ctx.is_cancelled() {
            return Ok(Vec::new());
        }
        let Some(server) = self.server.upgrade() else {
            return Ok(Vec::new());
        };
        let names = server.feature_enabled("phpParameterHints");
        let by_reference = server.feature_enabled("phpReferenceHints");
        let closures = server.feature_enabled("phpClosureParameterHints");
        if !names && !by_reference && !closures {
            return Ok(Vec::new());
        }
        let (start, end) = inlay_hint_byte_range(doc, request.params.range);
        let visible = TextRange::new(start.into(), end.into());
        let Some(root) = doc.root() else {
            return Ok(Vec::new());
        };
        let Some(state) = swlsp_lsp_phpanalysis::for_document(&self.php, doc)? else {
            return Ok(Vec::new());
        };

        let mut options = CallHints {
            doc,
            state: &state,
            visible,
            names,
            references: by_reference,
            closures,
            bound_references: None,
            target_cache: HashMap::new(),
        };
        let mut hints = Vec::new();
        let mut walk = root.preorder();
        let mut steps: usize = 0;
        while let Some(event) = walk.next() {
            let WalkEvent::Enter(call) = event else {
                continue;
            };
            if (steps & 0xff) == 0 {
                ctx.check()?;
            }
            steps += 1;
            if call.text_range().start() >= visible.end() {
                break;
            }
            if call.text_range().end() <= visible.start() {
                walk.skip_subtree();
                continue;
            }
            let Some(name) = callee_name(&call) else {
                continue;
            };
            let Some(reference) = options.reference_at(ctx, name.range_trimmed_trivia())? else {
                continue;
            };
            options.call_hints(ctx, &call, reference, &mut hints)?;
        }
        hints.sort_by_key(|h| (h.position.line, h.position.character));
        Ok(hints)
    }
}

impl<'a> CallHints<'a> {
    // A multi-line call can start above the viewport. Build the reference
    // index lazily on the first visible call so viewports without calls do
    // not scan the document's references.
    fn reference_at(
        &mut self,
        ctx: &Context,
        range: TextRange,
    ) -> ProviderResult<Option<&'a Reference>> {
        if self.bound_references.is_none() {
            let mut map = HashMap::new();
            for (index, reference) in self.state.document.references.iter().enumerate() {
                if (index & 0xff) == 0 {
                    ctx.check()?;
                }
                if !reference.origin.is_literal()
                    && reference.range.start() < self.visible.end()
                    && matches!(
                        reference.kind,
                        NameKind::Function | NameKind::Class | NameKind::Member
                    )
                {
                    map.insert(reference.range, reference);
                }
            }
            self.bound_references = Some(map);
        }
        Ok(self
            .bound_references
            .as_ref()
            .and_then(|map| map.get(&range).copied()))
    }

    // Resolve the signature lazily, only when a positional hint is visible or a
    // visible untyped callback parameter needs its expected callable signature.
    fn call_hints(
        &mut self,
        ctx: &Context,
        call: &SyntaxNode,
        reference: &'a Reference,
        hints: &mut Vec<InlayHint>,
    ) -> ProviderResult<()> {
        let doc = self.doc;
        let state = self.state;
        let visible = self.visible;
        let names = self.names;
        let by_reference = self.references;
        let mut target: Option<Option<Arc<Symbol>>> = None;
        let mut specialized: Option<Option<Vec<Parameter>>> = None;
        let mut unpacked = false;
        let mut saw_named = false;
        for (i, arg) in query::arguments(call).enumerate() {
            if (i & 0xff) == 0 {
                ctx.check()?;
            }
            if query::is_placeholder_argument(&arg) {
                continue;
            }
            if arg.child_token_of_kind(TK_ELLIPSIS).is_some() {
                unpacked = true;
                continue;
            }
            let is_named = arg.kind() == PHP_NAMED_ARGUMENT;
            if is_named {
                saw_named = true;
            } else if unpacked || saw_named {
                continue;
            }
            if arg.text_range().end() <= visible.start() {
                continue;
            }
            let Some(value) = arg.children().last() else {
                continue;
            };
            let offset = value.range_trimmed_trivia().start();
            if offset >= visible.end() {
                break;
            }
            let callback =
                self.closures && matches!(value.kind(), PHP_ARROW_FUNCTION | PHP_CLOSURE);
            let positional =
                arg.kind() == PHP_ARGUMENT && visible.contains(offset) && (names || by_reference);
            if !callback && !positional {
                continue;
            }
            if positional {
                let symbol = target
                    .get_or_insert_with(|| {
                        resolve_target(state, &mut self.target_cache, call, reference)
                    })
                    .as_deref();
                if let Some(symbol) = symbol {
                    let params = &symbol.parameters;
                    if let Some(param) = positional_param(params, i)
                        && let Some(hint) = argument_hint(
                            doc,
                            names,
                            by_reference,
                            &value,
                            param,
                            i >= params.len(),
                        )
                    {
                        hints.push(hint);
                    }
                }
            }
            if callback {
                let arg_name = is_named.then(|| query::argument_name(&arg));
                super::closure::append(
                    ctx,
                    doc,
                    &state.document,
                    visible,
                    &value,
                    |param_index, variadic| {
                        let symbol = target
                            .get_or_insert_with(|| {
                                resolve_target(state, &mut self.target_cache, call, reference)
                            })
                            .as_deref()?;
                        let params = specialized
                            .get_or_insert_with(|| {
                                super::closure::specialize(state, call, reference, symbol)
                            })
                            .as_deref()
                            .unwrap_or(&symbol.parameters);
                        let expected = match arg_name.as_deref() {
                            Some(name) => named_param(params, name),
                            None => positional_param(params, i),
                        }?;
                        super::closure::expected_parameter_type(expected, param_index, variadic)
                    },
                    hints,
                )?;
            }
        }
        Ok(())
    }
}

fn resolve_target<'a>(
    state: &State,
    cache: &mut TargetCache<'a>,
    call: &SyntaxNode,
    reference: &'a Reference,
) -> Option<Arc<Symbol>> {
    if reference.resolved.is_empty() && reference.candidate_ids().is_empty() {
        return None;
    }
    let is_new = call.kind() == PHP_OBJECT_CREATION;
    if reference.candidate_ids().is_empty() && !reference.resolved.is_empty() {
        let key = (reference.resolved.as_str(), is_new);
        if let Some(cached) = cache.get(&key) {
            return cached.clone();
        }
        let resolved = lookup_single_target(state, call, reference).map(Arc::new);
        cache.insert(key, resolved.clone());
        return resolved;
    }
    lookup_single_target(state, call, reference).map(Arc::new)
}

fn lookup_single_target(state: &State, call: &SyntaxNode, reference: &Reference) -> Option<Symbol> {
    let targets = invocation_targets(&state.snapshot, reference, call);
    let [target]: [_; 1] = targets.try_into().ok()?;
    matches!(target.kind, SymbolKind::Function | SymbolKind::Method).then_some(target)
}

fn positional_param(params: &[Parameter], index: usize) -> Option<&Parameter> {
    params
        .get(index)
        .or_else(|| params.last().filter(|p| p.flags.has(Flags::VARIADIC)))
}

fn named_param<'a>(params: &'a [Parameter], name: &str) -> Option<&'a Parameter> {
    params
        .iter()
        .find(|p| p.name.trim_start_matches('$') == name)
        .or_else(|| params.last().filter(|p| p.flags.has(Flags::VARIADIC)))
}

fn argument_hint(
    doc: &TextDocument,
    names: bool,
    by_reference: bool,
    value: &SyntaxNode,
    parameter: &Parameter,
    repeated: bool,
) -> Option<InlayHint> {
    let name = parameter.name.trim_start_matches('$');
    let range = value.range_trimmed_trivia();
    let reference = by_reference && parameter.flags.has(Flags::BY_REFERENCE);
    let show_name = names
        && !repeated
        && !name.is_empty()
        && !(value.kind() == PHP_VARIABLE && query::variable_name(value) == name);
    let label = match (show_name, reference) {
        (true, true) => format!("&{name}:"),
        (true, false) => format!("{name}:"),
        (false, true) => "&".to_owned(),
        (false, false) => return None,
    };
    Some(InlayHint {
        position: position(doc, range.start().into()),
        label: InlayHintLabel::String(label),
        kind: Some(InlayHintKind::PARAMETER),
        padding_right: show_name,
        ..Default::default()
    })
}
