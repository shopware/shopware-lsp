//! PHP navigation to inferred object types and method contracts.

use std::collections::HashSet;
use std::sync::Arc;
use swlsp_php::DocumentTypeExt as _;

use swlsp_lsp::{Context, DefinitionRequest, LocationProvider};
use swlsp_lsp_protocol::Location;
use swlsp_parser_php::syntax::{
    PHP_FUNCTION_CALL, PHP_MEMBER_ACCESS, PHP_MEMBER_CALL, PHP_NAME, PHP_OBJECT_CREATION,
    PHP_SCOPED_ACCESS, PHP_SCOPED_CALL, PHP_VARIABLE,
};
use swlsp_php::PhpContext;
use swlsp_php_resolver::MemberResolver;
use swlsp_php_semantic::{Flags, Symbol, SymbolKind, SymbolView};
use swlsp_php_types::{Kind, Type};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextSize};

use crate::Provider;
use crate::completion::request_offset;
use crate::helpers::{is_php, locations_for_symbols};
use crate::navigation::symbols_at;

pub struct TypeDefinition(pub Arc<Provider>);
pub struct Declaration(pub Arc<Provider>);

impl LocationProvider for TypeDefinition {
    fn locations(&self, ctx: &Context, request: &DefinitionRequest) -> Vec<Location> {
        targets(&self.0, ctx, request, object_types)
    }
}

impl LocationProvider for Declaration {
    fn locations(&self, ctx: &Context, request: &DefinitionRequest) -> Vec<Location> {
        targets(&self.0, ctx, request, declarations)
    }
}

fn targets(
    provider: &Provider,
    ctx: &Context,
    request: &DefinitionRequest,
    resolve: fn(&Context, &PhpContext, u32) -> Vec<Symbol>,
) -> Vec<Location> {
    if ctx.is_cancelled() || !is_php(&request.params.text_document.uri) {
        return Vec::new();
    }
    let Some(index) = request.line_index() else {
        return Vec::new();
    };
    let Some(php) = provider.php_context(request) else {
        return Vec::new();
    };
    let mut symbols = resolve(ctx, &php, request_offset(index, request.params.position));
    symbols.retain(|s| !s.flags.has(Flags::INTERNAL));
    let mut locations = locations_for_symbols(&symbols, request.document.as_deref());
    locations.sort_by(|a, b| {
        (
            &a.uri,
            a.range.start.line,
            a.range.start.character,
            a.range.end.line,
            a.range.end.character,
        )
            .cmp(&(
                &b.uri,
                b.range.start.line,
                b.range.start.character,
                b.range.end.line,
                b.range.end.character,
            ))
    });
    locations.dedup();
    locations
}

fn classes<'a>(
    ctx: &Context,
    php: &'a PhpContext,
    ty: &Type,
    owner: Option<SymbolView<'a>>,
    result: &mut Vec<SymbolView<'a>>,
) {
    if ctx.is_cancelled() {
        return;
    }
    match ty.kind() {
        Kind::Union | Kind::Intersection => {
            for part in ty.arguments() {
                classes(ctx, php, part, owner, result);
            }
        }
        Kind::Object if !ty.name().is_empty() => result.extend(php.snapshot.class_views(ty.name())),
        Kind::SelfType | Kind::Static | Kind::Parent => {
            let owner = owner
                .filter(|s| s.kind().is_class_like())
                .or_else(|| php.snapshot.symbol_view(&php.inside_class.as_ref()?.id));
            if ty.kind() == Kind::Parent {
                if let Some(parent) = owner.and_then(|class| class.hierarchy_names().1.first()) {
                    result.extend(php.snapshot.class_views(parent));
                }
            } else {
                result.extend(owner);
            }
        }
        _ => {}
    }
}

fn materialize_unique(views: &[SymbolView<'_>]) -> Vec<Symbol> {
    let mut seen = HashSet::with_capacity(views.len());
    views
        .iter()
        .filter(|view| seen.insert(view.id()))
        .map(SymbolView::materialize_stored)
        .collect()
}

fn expression_target_node(php: &PhpContext, offset: u32) -> Option<SyntaxNode> {
    let at = TextSize::from(offset);
    // Prefer flow-sensitive facts, but never cross an argument or receiver
    // boundary and accidentally return the enclosing call's or member's type.
    for node in php.node.iter().flat_map(|node| node.ancestors()) {
        match node.kind() {
            PHP_NAME => continue,
            PHP_MEMBER_ACCESS | PHP_MEMBER_CALL | PHP_SCOPED_ACCESS | PHP_SCOPED_CALL => {
                if let Some(receiver) = node.children().next() {
                    let range = receiver.range_trimmed_trivia();
                    if range.start() <= at && at <= range.end() {
                        // Static accesses (`Factory::$prop`, `Factory::CONST`, `Factory::class`)
                        // parse as `PHP_MEMBER_ACCESS`, so guard all four member forms.
                        return (receiver.kind() != PHP_NAME).then_some(receiver);
                    }
                }
                return Some(node);
            }
            PHP_VARIABLE | PHP_FUNCTION_CALL | PHP_OBJECT_CREATION => return Some(node),
            _ => return None,
        }
    }
    None
}

fn object_types(ctx: &Context, php: &PhpContext, offset: u32) -> Vec<Symbol> {
    let mut types = Vec::new();
    if let Some(node) = expression_target_node(php, offset) {
        let ty = php.document.type_of(&node).ty;
        if !ty.is_unknown() {
            classes(ctx, php, &ty, None, &mut types);
            return materialize_unique(&types);
        }
    }
    let mut result = Vec::new();
    for symbol in symbols_at(php, offset) {
        if symbol.is_class_like() {
            result.push(symbol);
        } else {
            let ty = if symbol.is_function_like() {
                &symbol.return_type
            } else {
                &symbol.ty
            };
            let owner = php.snapshot.symbol_view(&symbol.container);
            classes(ctx, php, ty, owner, &mut types);
        }
    }
    result.extend(materialize_unique(&types));
    result
}

fn declarations(ctx: &Context, php: &PhpContext, offset: u32) -> Vec<Symbol> {
    let symbols = symbols_at(php, offset);
    let Some(method) = symbols.iter().find(|s| s.kind == SymbolKind::Method) else {
        return symbols;
    };
    let mut owners = Vec::new();
    if let Some(reference) = swlsp_php::reference_at(&php.document, offset) {
        classes(ctx, php, &reference.receiver, None, &mut owners);
    }
    if owners.is_empty() {
        owners.extend(
            symbols
                .iter()
                .filter_map(|s| php.snapshot.symbol_view(&s.container)),
        );
    }
    let resolver = MemberResolver::new(&php.snapshot);
    let mut result = Vec::new();
    {
        let mut seen_owners = HashSet::with_capacity(owners.len());
        let mut seen_results = HashSet::new();
        // A subclass can add a contract to an inherited method. Search each
        // receiver independently so an unrelated union arm keeps its own fallback.
        for owner in owners {
            if ctx.is_cancelled() {
                return Vec::new();
            }
            if !seen_owners.insert(owner.id()) {
                continue;
            }
            let candidates = resolver.method_declarations(owner, &method.name);
            let mut found_contract = false;
            for candidate in &candidates {
                if candidate.flags().has(Flags::INTERNAL) {
                    continue;
                }
                if candidate.flags().has(Flags::ABSTRACT)
                    || php
                        .snapshot
                        .symbol_view(candidate.container())
                        .is_some_and(|class| class.kind() == SymbolKind::Interface)
                {
                    found_contract = true;
                    if seen_results.insert(candidate.id()) {
                        result.push(candidate.materialize_stored());
                    }
                }
            }
            if !found_contract {
                for symbol in &symbols {
                    if candidates.iter().any(|c| c.id() == symbol.id.as_str())
                        && seen_results.insert(symbol.id.as_str())
                    {
                        result.push(symbol.clone());
                    }
                }
            }
        }
    }
    if result.is_empty() { symbols } else { result }
}
