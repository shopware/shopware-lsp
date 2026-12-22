//! Classify bound PHP names and project them onto lexical identifier spans.

use std::collections::HashMap;

use swlsp_lsp::{
    Context, ProviderResult, SemanticToken, SemanticTokensProvider, SemanticTokensRequest,
};
use swlsp_lsp_phpanalysis::State;
use swlsp_lsp_protocol::*;
use swlsp_parser_php::{query, syntax::*};
use swlsp_php::PhpIndex;
use swlsp_php_resolver::{ImportKind, NameContext, parse_use_declaration};
use swlsp_php_semantic::{Flags, NameKind, ScopeKind, Snapshot, SymbolKind, SymbolView};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize, rowan::NodeOrToken};

pub(crate) struct PhpSymbolProvider(pub Option<PhpIndex>);

impl SemanticTokensProvider for PhpSymbolProvider {
    fn get_semantic_tokens(
        &self,
        ctx: &Context,
        request: &SemanticTokensRequest,
    ) -> ProviderResult<Vec<SemanticToken>> {
        let doc = &request.document;
        let Some(index) = &self.0 else {
            return Ok(Vec::new());
        };
        if !super::has_suffix_fold(&doc.uri, ".php") {
            return Ok(Vec::new());
        }
        ctx.check()?;
        let Some(root) = doc.root() else {
            return Ok(Vec::new());
        };
        let Some(state) = swlsp_lsp_phpanalysis::for_document(index, doc)? else {
            return Ok(Vec::new());
        };
        let document = &state.document;
        let mut spans = Vec::with_capacity(document.symbols.len() + document.references.len() + 16);
        for symbol in &document.symbols {
            // The corresponding parameter owns a promoted property's declaration.
            if symbol.selection_range.is_empty()
                || symbol.flags.has(Flags::SYNTHETIC)
                || (symbol.kind == SymbolKind::Property && symbol.flags.has(Flags::PROMOTED))
            {
                continue;
            }
            let default_library =
                symbol.flags.has(Flags::GENERATED_STUB) || symbol.path.starts_with("phpstub://");
            if let Some(mut span) = classify(
                symbol.selection_range,
                symbol.kind,
                symbol.flags,
                default_library,
            ) {
                span.modifiers |= SEMANTIC_MODIFIER_DECLARATION;
                spans.push(span);
            }
        }
        ctx.check()?;
        // Repeated references to the same symbol (e.g. `$this`, common types
        // and methods) share one snapshot lookup per unique resolved ID.
        let mut target_cache: HashMap<&str, Option<(SymbolKind, Flags, bool)>> = HashMap::new();
        for reference in &document.references {
            if reference.origin.is_literal() {
                continue;
            }
            let resolved = reference.resolved.as_str();
            let resolved_target = if resolved.is_empty() {
                None
            } else {
                *target_cache.entry(resolved).or_insert_with(|| {
                    state
                        .snapshot
                        .symbol_view(resolved)
                        .map(|target| resolve_target(&state.snapshot, target))
                })
            };
            let (kind, flags, default_library) = match resolved_target {
                Some(entry) => entry,
                None => {
                    let kind = match reference.kind {
                        NameKind::Class => SymbolKind::Class,
                        NameKind::Function => SymbolKind::Function,
                        NameKind::Member => reference.target_kind,
                        NameKind::Variable => SymbolKind::Local,
                        NameKind::Constant => continue,
                    };
                    (kind, Flags::empty(), false)
                }
            };
            if let Some(mut span) = classify(reference.range, kind, flags, default_library) {
                if reference.write {
                    span.modifiers |= SEMANTIC_MODIFIER_MODIFICATION;
                }
                spans.push(span);
            }
        }
        ctx.check()?;
        collect_header_spans(&root, &state.snapshot, &mut spans);
        emit_tokens(ctx, &root, &state, spans)
    }
}

fn resolve_target(snapshot: &Snapshot, target: SymbolView<'_>) -> (SymbolKind, Flags, bool) {
    let flags = target.flags();
    if flags.has(Flags::CLASS_ALIAS)
        && let Some(resolved) = snapshot.class_alias_target(target.id())
    {
        let mut combined = resolved.flags;
        if flags.has(Flags::DEPRECATED) {
            combined |= Flags::DEPRECATED;
        }
        let default_library =
            combined.has(Flags::GENERATED_STUB) || resolved.path.starts_with("phpstub://");
        return (resolved.kind, combined, default_library);
    }
    let default_library =
        flags.has(Flags::GENERATED_STUB) || target.path().starts_with("phpstub://");
    (target.kind(), flags, default_library)
}

/// Collects namespace declaration and `use` import spans from top-level and
/// braced-namespace statement lists without traversing declaration bodies.
fn collect_header_spans(root: &SyntaxNode, snapshot: &Snapshot, spans: &mut Vec<SemanticToken>) {
    for child in root.children() {
        match child.kind() {
            PHP_NAMESPACE => {
                if let Some(name) = child.child_node_of_kind(PHP_NAME) {
                    spans.push(SemanticToken {
                        range: name.range_trimmed_trivia(),
                        token_type: SEMANTIC_TOKEN_NAMESPACE,
                        modifiers: SEMANTIC_MODIFIER_DECLARATION,
                    });
                }
                if let Some(block) = child.child_node_of_kind(PHP_BLOCK) {
                    for statement in block.children() {
                        if statement.kind() == PHP_USE_DECLARATION {
                            imports(&statement, snapshot, spans);
                        }
                    }
                }
            }
            PHP_USE_DECLARATION => imports(&child, snapshot, spans),
            _ => {}
        }
    }
}

fn classify(
    range: TextRange,
    kind: SymbolKind,
    flags: Flags,
    default_library: bool,
) -> Option<SemanticToken> {
    use SymbolKind::*;
    let token_type = match kind {
        Class => SEMANTIC_TOKEN_CLASS,
        Interface => SEMANTIC_TOKEN_INTERFACE,
        Trait => SEMANTIC_TOKEN_TYPE,
        Enum => SEMANTIC_TOKEN_ENUM,
        EnumCase => SEMANTIC_TOKEN_ENUM_MEMBER,
        Function => SEMANTIC_TOKEN_FUNCTION,
        Method => SEMANTIC_TOKEN_METHOD,
        Property | ClassConstant => SEMANTIC_TOKEN_PROPERTY,
        Local | GlobalConstant => SEMANTIC_TOKEN_VARIABLE,
        Parameter => SEMANTIC_TOKEN_PARAMETER,
        Namespace | Closure | TypeAlias | Template => return None,
    };
    let mut modifiers = 0;
    if matches!(kind, ClassConstant | GlobalConstant | EnumCase) || flags.has(Flags::READONLY) {
        modifiers |= SEMANTIC_MODIFIER_READONLY;
    }
    if matches!(kind, ClassConstant | EnumCase) || flags.has(Flags::STATIC) {
        modifiers |= SEMANTIC_MODIFIER_STATIC;
    }
    if flags.has(Flags::ABSTRACT) {
        modifiers |= SEMANTIC_MODIFIER_ABSTRACT;
    }
    if flags.has(Flags::DEPRECATED) {
        modifiers |= SEMANTIC_MODIFIER_DEPRECATED;
    }
    if default_library {
        modifiers |= SEMANTIC_MODIFIER_DEFAULT_LIBRARY;
    }
    Some(SemanticToken {
        range,
        token_type,
        modifiers,
    })
}

fn group_prefix_start(node: &SyntaxNode, brace_start: TextSize) -> Option<TextSize> {
    let mut tokens = node
        .children_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia() && token.text_range().start() < brace_start);
    let first = tokens.next()?;
    if !first.text().eq_ignore_ascii_case("use") {
        return None;
    }
    let next = tokens.next()?;
    let prefix = if next.text().eq_ignore_ascii_case("function")
        || next.text().eq_ignore_ascii_case("const")
    {
        tokens.next()?
    } else {
        next
    };
    Some(prefix.text_range().start())
}

fn imports(node: &SyntaxNode, snapshot: &Snapshot, spans: &mut Vec<SemanticToken>) {
    let Some(list) = query::use_items(node) else {
        return;
    };
    // Grouped imports share a namespace prefix outside the item ranges.
    if let Some(brace) = node.child_token_of_kind(TK_OPEN_BRACE)
        && let Some(start) = group_prefix_start(node, brace.text_range().start())
    {
        spans.push(super::token(
            TextRange::new(start, brace.text_range().start()),
            SEMANTIC_TOKEN_NAMESPACE,
        ));
    }
    for item in list.items {
        let imports = parse_use_declaration(&item.text);
        let [import] = imports.as_slice() else {
            continue;
        };
        let (targets, fallback) = match import.kind {
            ImportKind::Class => (snapshot.class_views(&import.target), SymbolKind::Class),
            ImportKind::Function => (
                snapshot.function_views(&import.target),
                SymbolKind::Function,
            ),
            ImportKind::Constant => (
                snapshot.constant_views(&import.target),
                SymbolKind::GlobalConstant,
            ),
        };
        let (kind, flags, default_library) = match targets.as_slice() {
            [target] => resolve_target(snapshot, *target),
            _ => (fallback, Flags::empty(), false),
        };
        if let Some(span) = classify(item.name_range, kind, flags, default_library) {
            spans.push(span);
            if item.range.end() > item.name_range.end()
                && !import.alias.is_empty()
                && let Some(alias_start) = item
                    .range
                    .end()
                    .checked_sub(TextSize::from(import.alias.len() as u32))
                && alias_start >= item.name_range.end()
            {
                spans.push(SemanticToken {
                    range: TextRange::new(alias_start, item.range.end()),
                    modifiers: span.modifiers | SEMANTIC_MODIFIER_DECLARATION,
                    ..span
                });
            }
        }
    }
}

fn resolve_bare_constant(
    node: &SyntaxNode,
    range: TextRange,
    namespaces: &[(TextRange, NameContext)],
    snapshot: &Snapshot,
) -> Option<SemanticToken> {
    let (_, names) = namespaces
        .iter()
        .rev()
        .find(|(scope_range, _)| scope_range.contains_range(range))?;
    for name in names.resolve_constant(&query::name_value(node)) {
        let targets = snapshot.constant_views(&name);
        if targets.is_empty() {
            continue;
        }
        if let [target] = targets.as_slice() {
            let (kind, flags, default_library) = resolve_target(snapshot, *target);
            return classify(range, kind, flags, default_library);
        }
        break;
    }
    None
}

// One ordered CST pass resolves bare constant references (only for `PHP_NAME`
// nodes not already covered by a bound span), splits qualified names at
// separators, and excludes synthetic references inside strings or comments.
// Declarations win ties.
fn emit_tokens(
    ctx: &Context,
    root: &SyntaxNode,
    state: &State,
    mut spans: Vec<SemanticToken>,
) -> ProviderResult<Vec<SemanticToken>> {
    spans.sort_by_key(|span| {
        (
            span.range.start(),
            span.modifiers & SEMANTIC_MODIFIER_DECLARATION == 0,
            span.range.end(),
        )
    });
    // The binder records imports on namespace and file scopes. Only these
    // scopes affect constant lookup, regardless of function nesting.
    let namespaces: Vec<_> = state
        .document
        .scopes
        .iter()
        .filter(|scope| matches!(scope.kind, ScopeKind::File | ScopeKind::Namespace))
        .map(|scope| {
            (
                scope.range,
                NameContext::with_imports(scope.namespace.clone(), &scope.imports),
            )
        })
        .collect();
    let mut result = Vec::with_capacity(spans.len() + 16);
    let mut spans = spans.into_iter().peekable();
    let mut const_span: Option<SemanticToken> = None;
    for (step, element) in root.descendants_with_tokens().enumerate() {
        if (step & 0xff) == 0 {
            ctx.check()?;
        }
        match element {
            NodeOrToken::Node(node) => {
                if node.kind() != PHP_NAME {
                    continue;
                }
                let range = node.range_trimmed_trivia();
                while spans
                    .peek()
                    .is_some_and(|span| span.range.end() <= range.start())
                {
                    spans.next();
                }
                // Almost all `PHP_NAME` nodes (types, calls, members, imports,
                // declarations) are already covered by `spans`. Only check
                // uncovered names as bare constant references.
                if spans
                    .peek()
                    .is_some_and(|span| span.range.contains_range(range))
                {
                    continue;
                }
                if query::is_constant_reference(&node) {
                    const_span = resolve_bare_constant(&node, range, &namespaces, &state.snapshot);
                }
            }
            NodeOrToken::Token(token) => {
                if !matches!(token.kind(), TK_IDENTIFIER | TK_VARIABLE | TK_KEYWORD) {
                    continue;
                }
                let range = token.text_range();
                while spans
                    .peek()
                    .is_some_and(|span| span.range.end() <= range.start())
                {
                    spans.next();
                }
                if const_span.is_some_and(|span| span.range.end() <= range.start()) {
                    const_span = None;
                }
                let active = spans
                    .peek()
                    .copied()
                    .filter(|span| span.range.contains_range(range))
                    .or_else(|| const_span.filter(|span| span.range.contains_range(range)));
                let Some(span) = active else {
                    continue;
                };
                if range.end() == span.range.end() {
                    let mut token_span = SemanticToken { range, ..span };
                    if token.kind() == TK_VARIABLE
                        && token_span.modifiers & SEMANTIC_MODIFIER_DECLARATION == 0
                        && token
                            .parent()
                            .is_some_and(|node| query::variable_is_write(&node))
                    {
                        token_span.modifiers |= SEMANTIC_MODIFIER_MODIFICATION;
                    }
                    result.push(token_span);
                } else if matches!(token.kind(), TK_IDENTIFIER | TK_KEYWORD) {
                    result.push(SemanticToken {
                        range,
                        token_type: SEMANTIC_TOKEN_NAMESPACE,
                        modifiers: if span.token_type == SEMANTIC_TOKEN_NAMESPACE {
                            span.modifiers
                        } else {
                            0
                        },
                    });
                }
            }
        }
    }
    Ok(result)
}
