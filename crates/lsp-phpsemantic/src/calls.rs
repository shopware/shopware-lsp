//! Call hierarchy for named PHP functions and methods.

mod constructors;
mod prefilter;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use serde_json::json;
use swlsp_lsp::{
    CallHierarchyCallsRequest, CallHierarchyPrepareRequest, CallHierarchyProvider, Context,
    ProviderResult, TextDocument,
};
use swlsp_lsp_protocol::{
    CallHierarchyIncomingCall, CallHierarchyItem, CallHierarchyOutgoingCall, Range,
    SymbolKind as LspKind,
};
use swlsp_parser_php::{
    query,
    syntax::{
        PHP_ARROW_FUNCTION, PHP_ATTRIBUTE, PHP_CLOSURE, PHP_FUNCTION_CALL,
        PHP_FUNCTION_DECLARATION, PHP_MEMBER_CALL, PHP_METHOD_DECLARATION, PHP_NAME,
        PHP_OBJECT_CREATION, PHP_PROPERTY_HOOK, PHP_SCOPED_CALL, TK_NULLSAFE_OBJECT_OPERATOR,
        TK_OBJECT_OPERATOR, TK_SCOPE_RESOLUTION,
    },
};
use swlsp_php::PhpIndex;
use swlsp_php_semantic::{Flags, Reference, Snapshot, Symbol, SymbolId, SymbolKind};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, rowan::NodeOrToken};
use swlsp_uriutil::{file_uri, filepath, path};

use crate::Provider;
use crate::completion::request_offset;
use crate::diagnostics::reference_candidates;
use crate::helpers::{LocationCache, is_php, range_from_text};
use crate::navigation::symbols_at;

use self::prefilter::{CandidateSite, SiteKind};

fn callable(symbol: &Symbol) -> bool {
    matches!(symbol.kind, SymbolKind::Function | SymbolKind::Method)
        && !symbol.flags.has(Flags::INTERNAL | Flags::SYNTHETIC)
}

fn detail(symbol: &Symbol) -> String {
    let fq = symbol.fully_qualified.as_str();
    if let Some(rest) = fq.strip_prefix("{anonymous@")
        && let Some((_, tail)) = rest.split_once('}')
    {
        return format!("{{anonymous}}{tail}");
    }
    fq.to_owned()
}

fn clean_uri_path(uri: &str) -> Option<String> {
    Some(filepath::clean(&path(uri).ok()?))
}

fn read_source_lossy(path: &str) -> Option<String> {
    let raw = std::fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&raw).into_owned())
}

fn sort_and_dedup_ranges(ranges: &mut Vec<Range>) {
    ranges.sort_by_key(|r| (r.start.line, r.start.character, r.end.line, r.end.character));
    ranges.dedup();
}

fn item(symbol: &Symbol, cache: &mut LocationCache<'_>) -> Option<CallHierarchyItem> {
    if !callable(symbol) {
        return None;
    }
    let selection = cache.symbol(symbol);
    if selection.range.start == selection.range.end {
        return None;
    }
    Some(CallHierarchyItem {
        name: symbol.name.to_string(),
        kind: if symbol.kind == SymbolKind::Method {
            LspKind::METHOD
        } else {
            LspKind::FUNCTION
        },
        tags: Vec::new(),
        detail: detail(symbol),
        uri: selection.uri,
        range: cache.text_range(&symbol.path, symbol.range).range,
        selection_range: selection.range,
        data: Some(json!({"phpCallable": symbol.id.as_str()})),
    })
}

/// Targets of a bound call, including the constructor selected by `new`.
pub fn invocation_targets(
    snapshot: &Snapshot,
    reference: &Reference,
    call: &SyntaxNode,
) -> Vec<Symbol> {
    let symbols = reference_candidates(snapshot, reference);
    if call.kind() == PHP_OBJECT_CREATION {
        constructors::targets(snapshot, symbols)
    } else {
        symbols
    }
}

/// Direct callee of a named invocation. Dynamic expressions have no fixed name.
pub fn callee_name(call: &SyntaxNode) -> Option<SyntaxNode> {
    match call.kind() {
        PHP_FUNCTION_CALL | PHP_OBJECT_CREATION => {
            call.children().next().filter(|n| n.kind() == PHP_NAME)
        }
        PHP_MEMBER_CALL | PHP_SCOPED_CALL => {
            let mut after_operator = false;
            for element in call.children_with_tokens() {
                match element {
                    NodeOrToken::Token(token)
                        if matches!(
                            token.kind(),
                            TK_OBJECT_OPERATOR | TK_NULLSAFE_OBJECT_OPERATOR | TK_SCOPE_RESOLUTION
                        ) =>
                    {
                        after_operator = true;
                    }
                    NodeOrToken::Token(token) if after_operator && !token.kind().is_trivia() => {
                        return None;
                    }
                    NodeOrToken::Node(node) if after_operator => {
                        return (node.kind() == PHP_NAME).then_some(node);
                    }
                    _ => {}
                }
            }
            None
        }
        _ => None,
    }
}

// A reference to a callable can also be an import, a first-class callable,
// a PHPUnit expectation or a data provider. Only count actual invocations.
fn invocation(root: &SyntaxNode, range: TextRange) -> Option<SyntaxNode> {
    if !root.text_range().contains_range(range) {
        return None;
    }
    let node = root.node_at(range.start())?;
    let call = node.ancestors().find(|n| {
        matches!(
            n.kind(),
            PHP_FUNCTION_CALL | PHP_MEMBER_CALL | PHP_SCOPED_CALL | PHP_OBJECT_CREATION
        )
    })?;
    let name = callee_name(&call)?;
    if !name.text_range().contains_range(range) || query::is_partial_application(&call) {
        return None;
    }
    Some(call)
}

fn caller_name(call: &SyntaxNode) -> Option<TextRange> {
    // The closest enclosing scope owns this site. Closures, arrow functions,
    // property hooks, and attribute arguments are excluded.
    let owner = call.ancestors().find(|node| {
        matches!(
            node.kind(),
            PHP_FUNCTION_DECLARATION
                | PHP_METHOD_DECLARATION
                | PHP_CLOSURE
                | PHP_ARROW_FUNCTION
                | PHP_PROPERTY_HOOK
                | PHP_ATTRIBUTE
        )
    })?;
    if !matches!(
        owner.kind(),
        PHP_FUNCTION_DECLARATION | PHP_METHOD_DECLARATION
    ) {
        return None;
    }
    Some(query::direct_child(&owner, PHP_NAME)?.range_trimmed_trivia())
}

fn reference_matches(reference: &Reference, mut matches: impl FnMut(&SymbolId) -> bool) -> bool {
    matches(&reference.resolved) || reference.candidate_ids().iter().any(matches)
}

struct Session<'a> {
    index: &'a PhpIndex,
    snapshot: Arc<Snapshot>,
    target_snapshot: Arc<Snapshot>,
    open: BTreeMap<String, &'a Arc<TextDocument>>,
    target: Symbol,
}

impl<'a> Session<'a> {
    fn new(provider: &'a Provider, request: &'a CallHierarchyCallsRequest) -> Option<Self> {
        let id = request.item.data.as_ref()?.get("phpCallable")?.as_str()?;
        let index = provider.index.as_ref()?;
        let snapshot = index.semantic_snapshot();
        let open: BTreeMap<_, _> = request
            .documents
            .iter()
            .filter(|doc| is_php(&doc.uri))
            .filter_map(|doc| Some((clean_uri_path(&doc.uri)?, doc)))
            .collect();
        let target_path = clean_uri_path(&request.item.uri)?;
        // Never open an arbitrary path supplied in a round-tripped item.
        let (target, target_snapshot) = if let Some(doc) = open.get(&target_path) {
            let state = swlsp_lsp_phpanalysis::for_document(index, doc).ok()??;
            let target = state
                .document
                .symbols
                .iter()
                .find(|s| s.id.as_str() == id)?
                .clone();
            (target, state.snapshot.clone())
        } else {
            (snapshot.symbol(id)?, snapshot.clone())
        };
        if !callable(&target)
            || filepath::clean_cow(&target.path) != target_path
            || (!open.contains_key(&target_path) && !Path::new(&target_path).is_file())
        {
            return None;
        }
        Some(Self {
            index,
            snapshot,
            target_snapshot,
            open,
            target,
        })
    }

    fn source(&self, path: &str) -> Option<Arc<TextDocument>> {
        if let Some(doc) = self.open.get(filepath::clean_cow(path).as_ref()) {
            return Some(Arc::clone(doc));
        }
        let source = read_source_lossy(path)?;
        Some(Arc::new(TextDocument::new(file_uri(path), &source, 0)))
    }

    fn destination(
        &self,
        symbol: &Symbol,
        cache: &mut LocationCache<'_>,
    ) -> Option<CallHierarchyItem> {
        if let Some(doc) = self.open.get(filepath::clean_cow(&symbol.path).as_ref()) {
            let state = swlsp_lsp_phpanalysis::for_document(self.index, doc).ok()??;
            let current = state.document.symbols.iter().find(|s| s.id == symbol.id)?;
            return item(current, &mut LocationCache::new(Some(doc)));
        }
        item(symbol, cache)
    }
}

fn append_incoming<S: AsRef<[Symbol]>>(
    ctx: &Context,
    doc: &TextDocument,
    sites: Vec<CandidateSite>,
    symbols: impl FnOnce() -> S,
    result: &mut Vec<CallHierarchyIncomingCall>,
) -> ProviderResult<()> {
    let Some(root) = doc.root() else {
        return Ok(());
    };
    let mut groups: BTreeMap<_, Vec<Range>> = BTreeMap::new();
    for site in sites {
        ctx.check()?;
        if let Some(call) = invocation(&root, site.range)
            && site.kind.matches_call(call.kind())
            && let Some(owner) = caller_name(&call)
        {
            groups
                .entry(owner.start())
                .or_default()
                .push(range_from_text(doc.line_index(), site.range));
        }
    }
    if groups.is_empty() {
        return Ok(());
    }
    let mut cache = LocationCache::new(Some(doc));
    for symbol in symbols().as_ref() {
        ctx.check()?;
        if callable(symbol)
            && let Some(mut from_ranges) = groups.remove(&symbol.selection_range.start())
            && let Some(from) = item(symbol, &mut cache)
        {
            sort_and_dedup_ranges(&mut from_ranges);
            result.push(CallHierarchyIncomingCall { from, from_ranges });
        }
    }
    Ok(())
}

impl CallHierarchyProvider for Provider {
    fn prepare_call_hierarchy(
        &self,
        ctx: &Context,
        request: &CallHierarchyPrepareRequest,
    ) -> ProviderResult<Vec<CallHierarchyItem>> {
        ctx.check()?;
        if !is_php(&request.params.text_document.uri) {
            return Ok(Vec::new());
        }
        let (Some(lines), Some(php)) = (request.line_index(), self.php_context(request)) else {
            return Ok(Vec::new());
        };
        let mut cache = LocationCache::new(request.document.as_deref());
        let offset = request_offset(lines, request.params.position);
        let mut symbols = symbols_at(&php, offset);
        if let Some(reference) = swlsp_php::reference_at(&php.document, offset)
            && let Some(root) = request.root.as_ref()
            && invocation(root, reference.range)
                .is_some_and(|call| call.kind() == PHP_OBJECT_CREATION)
        {
            symbols = constructors::targets(&php.snapshot, symbols);
        }
        let mut seen = BTreeSet::new();
        Ok(symbols
            .iter()
            .filter(|s| seen.insert(s.id.clone()))
            .filter_map(|s| item(s, &mut cache))
            .collect())
    }

    fn incoming_calls(
        &self,
        ctx: &Context,
        request: &CallHierarchyCallsRequest,
    ) -> ProviderResult<Vec<CallHierarchyIncomingCall>> {
        ctx.check()?;
        let Some(session) = Session::new(self, request) else {
            return Ok(Vec::new());
        };
        let constructor_ids =
            constructors::class_ids(ctx, &session.target_snapshot, &session.target)?;
        // The reverse index supplies exact candidate ranges. Open buffers
        // replace their entire set, including newly added and deleted calls.
        let mut paths: BTreeMap<String, Vec<CandidateSite>> = BTreeMap::new();
        let mut collect_disk_sites = |id: &SymbolId, kind: SiteKind| -> ProviderResult<()> {
            for site in session.snapshot.references_to(id) {
                ctx.check()?;
                if !session
                    .open
                    .contains_key(filepath::clean_cow(&site.path).as_ref())
                {
                    paths
                        .entry(site.path.to_string())
                        .or_default()
                        .push(CandidateSite {
                            range: TextRange::new(site.range_start.into(), site.range_end.into()),
                            kind,
                        });
                }
            }
            Ok(())
        };
        collect_disk_sites(&session.target.id, SiteKind::Callable)?;
        for id in &constructor_ids {
            collect_disk_sites(id, SiteKind::Constructor)?;
        }

        let mut result = Vec::new();
        for doc in session.open.values() {
            ctx.check()?;
            let Some(state) = swlsp_lsp_phpanalysis::for_document(session.index, doc)? else {
                continue;
            };
            let mut sites = Vec::new();
            for reference in &state.document.references {
                ctx.check()?;
                if reference.origin.is_literal() {
                    continue;
                }
                if reference_matches(reference, |id| id == &session.target.id) {
                    sites.push(CandidateSite::callable(reference.range));
                } else if !constructor_ids.is_empty()
                    && reference_matches(reference, |id| constructor_ids.contains(id))
                {
                    sites.push(CandidateSite::constructor(reference.range));
                }
            }
            append_incoming(ctx, doc, sites, || &state.document.symbols, &mut result)?;
        }
        for (path, sites) in paths {
            ctx.check()?;
            let Ok(raw) = std::fs::read(&path) else {
                continue;
            };
            let source = String::from_utf8_lossy(&raw);
            let sites: Vec<_> = sites
                .into_iter()
                .filter(|&site| prefilter::may_be_invocation(source.as_bytes(), site))
                .collect();
            if sites.is_empty() {
                continue;
            }
            let doc = TextDocument::new(file_uri(&path), &source, 0);
            append_incoming(
                ctx,
                &doc,
                sites,
                || session.snapshot.symbols_in(&path),
                &mut result,
            )?;
        }
        Ok(result)
    }

    fn outgoing_calls(
        &self,
        ctx: &Context,
        request: &CallHierarchyCallsRequest,
    ) -> ProviderResult<Vec<CallHierarchyOutgoingCall>> {
        ctx.check()?;
        let Some(session) = Session::new(self, request) else {
            return Ok(Vec::new());
        };
        let Some(doc) = session.source(&session.target.path) else {
            return Ok(Vec::new());
        };
        let Some(state) = swlsp_lsp_phpanalysis::for_document(session.index, &doc)? else {
            return Ok(Vec::new());
        };
        let Some(root) = doc.root() else {
            return Ok(Vec::new());
        };
        let Some(target) = state
            .document
            .symbols
            .iter()
            .find(|s| s.id == session.target.id)
        else {
            return Ok(Vec::new());
        };
        let mut groups = BTreeMap::new();
        let mut cache = LocationCache::new(Some(&doc));
        for reference in &state.document.references {
            ctx.check()?;
            if reference.origin.is_literal() || !target.range.contains_range(reference.range) {
                continue;
            }
            let Some(call) = invocation(&root, reference.range) else {
                continue;
            };
            if caller_name(&call) != Some(target.selection_range) {
                continue;
            }
            for symbol in invocation_targets(&state.snapshot, reference, &call) {
                if !callable(&symbol) {
                    continue;
                }
                let call = groups.entry(symbol.id.clone()).or_insert_with(|| {
                    session
                        .destination(&symbol, &mut cache)
                        .map(|to| CallHierarchyOutgoingCall {
                            to,
                            from_ranges: Vec::new(),
                        })
                });
                if let Some(call) = call {
                    call.from_ranges
                        .push(range_from_text(doc.line_index(), reference.range));
                }
            }
        }
        Ok(groups
            .into_values()
            .flatten()
            .map(|mut call| {
                sort_and_dedup_ranges(&mut call.from_ranges);
                call
            })
            .collect())
    }
}
