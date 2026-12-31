//! Literal equality filter value completion. Resolve the field through the
//! same repository and association paths used by the diagnostics.
use super::{
    request_offset,
    values::{Edit, Mode},
};
use crate::dal_criteria::{
    CriteriaEntities,
    check::{PathCheck, check_criteria_path},
    filter::Values,
    php as scope,
};
use swlsp_lsp::{CompletionRequest, Context};
use swlsp_lsp_protocol::CompletionItem;
use swlsp_parser_js::{query as js, syntax as j};
use swlsp_parser_php::{query as php, syntax as p};
use swlsp_shopware_dal as dal;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

pub(super) fn twig(
    criteria: &CriteriaEntities,
    ctx: &Context,
    request: &CompletionRequest,
) -> Option<Vec<CompletionItem>> {
    let offset = request_offset(request)?;
    let pos = swlsp_twig::hash_value_or_item_at(request.root.as_ref()?, offset)?;
    criteria
        .scripts
        .as_ref()?
        .with_filter(ctx, request, &pos, |owner, field, many| {
            Edit::twig_filter(&pos, request.source(), offset, many)?.items(
                ctx,
                request,
                &criteria.catalog,
                owner,
                field,
            )
        })
}

pub(super) fn php(
    criteria: &CriteriaEntities,
    ctx: &Context,
    request: &CompletionRequest,
) -> Option<Vec<CompletionItem>> {
    let call = request
        .node
        .as_ref()?
        .ancestor_or_self_of_kind(p::PHP_OBJECT_CREATION)?;
    let first = php::argument(&call, 0)?;
    let index = usize::from(php::argument_name(&first) == "value");
    let literal = php::argument_expression(&call, index)?;
    let source = request.source();
    if literal.kind() != p::PHP_STRING {
        return None;
    }
    let (path, reference) = dal::php_field_reference(source, &literal)?;
    let dal::PhpFieldReference::Filter(class) = &reference else {
        return None;
    };
    if !path.is_closed_literal(source) || ctx.is_cancelled() {
        return None;
    }
    let mut scopes = scope::Scopes::new(
        request.root.as_ref()?,
        request.document.as_deref()?,
        criteria.repositories.as_deref(),
    );
    let kind = scope::filter_kind(&scopes.names, class)?;
    let values = Values::php(&literal, kind)?;
    let edit = position(ctx, request, &values)?;
    let snapshot = criteria.catalog.snapshot(ctx)?;
    let PathCheck::Scalar(owner, field) = scopes.check(
        ctx,
        &literal,
        &reference,
        &snapshot.definitions,
        path,
        &mut Vec::new(),
    )?
    else {
        return None;
    };
    edit.items(ctx, request, &criteria.catalog, owner, field)
}

pub(super) fn js(
    criteria: &CriteriaEntities,
    ctx: &Context,
    request: &CompletionRequest,
) -> Option<Vec<CompletionItem>> {
    let call = js::call_at(request.node.as_ref()?)?;
    let literal = js::argument_expression(&call, 0)?;
    if literal.kind() != j::JS_STRING || ctx.is_cancelled() {
        return None;
    }
    let values = Values::js(&literal)?;
    let source = request.source();
    let (path, _) = dal::js_field_path(source, &literal)?;
    if !path.is_closed_literal(source) {
        return None;
    }
    let edit = position(ctx, request, &values)?;
    let root = criteria.js_root(&literal)?;
    let snapshot = criteria.catalog.snapshot(ctx)?;
    let PathCheck::Scalar(owner, field) =
        check_criteria_path(&snapshot.definitions, &root, path, false, &mut Vec::new())?
    else {
        return None;
    };
    edit.items(ctx, request, &criteria.catalog, owner, field)
}

fn position(ctx: &Context, request: &CompletionRequest, values: &Values) -> Option<Edit> {
    let cursor = TextSize::from(request_offset(request)?);
    let source = request.source();
    let mut found = None;
    values.visit(ctx, |node| {
        if node.text_range().contains_inclusive(cursor) {
            found = scalar(node, source, cursor);
        }
    });
    if found.is_some() {
        return found;
    }
    // A missing expression is not a syntax node. Require a real delimiter
    // and an empty slot, so a cursor before another expression cannot insert
    // a second value or overwrite a comment.
    let left = source.get(..usize::from(cursor))?.trim_end();
    let right = source.get(usize::from(cursor)..)?.trim_start();
    let token = request
        .root
        .as_ref()?
        .token_at_offset(TextSize::of(left))
        .left_biased()?;
    let parent = token.parent()?;
    let mut mode = Mode::Scalar;
    if let Some(value) = &values.value {
        if !values.many
            || parent != *value
            || !matches!(value.kind(), p::PHP_ARRAY | j::JS_ARRAY)
            || !matches!(
                token.kind(),
                p::TK_OPEN_BRACKET
                    | j::TK_OPEN_BRACKET
                    | p::TK_COMMA
                    | j::TK_COMMA
                    | p::TK_OPEN_PAREN
            )
            || !(right.is_empty() || right.starts_with([']', ')']))
        {
            return None;
        }
    } else {
        match token.kind() {
            p::TK_COMMA | j::TK_COMMA
                if matches!(parent.kind(), p::PHP_ARGUMENT_LIST | j::JS_ARGUMENT_LIST)
                    && (right.is_empty() || right.starts_with(')')) => {}
            p::TK_COLON
                if parent.kind() == p::PHP_NAMED_ARGUMENT
                    && php::argument_name(&parent) == "value"
                    && (right.is_empty() || right.starts_with([',', ')'])) => {}
            _ => return None,
        }
        if values.many {
            mode = Mode::List;
        }
    }
    Some(Edit {
        range: TextRange::empty(cursor),
        quote: None,
        mode,
    })
}

fn scalar(node: &SyntaxNode, source: &str, cursor: TextSize) -> Option<Edit> {
    let mut range = node.range_trimmed_trivia();
    if !range.contains_inclusive(cursor) {
        return None;
    }
    let raw = source.get(usize::from(range.start())..usize::from(range.end()))?;
    let quote = match node.kind() {
        p::PHP_STRING | j::JS_STRING => {
            let quote = raw.chars().next()?;
            if !matches!(quote, '\'' | '"' | '`') {
                return None;
            }
            let rest = raw.strip_prefix(quote)?;
            let closed = rest.ends_with(quote);
            let start = range.start() + TextSize::from(1);
            let end = if closed {
                range.end() - TextSize::from(1)
            } else {
                cursor
            };
            if cursor < start || cursor > end {
                return None;
            }
            range = TextRange::new(start, end);
            let text = source.get(usize::from(start)..usize::from(end))?;
            if text.contains(['\\', quote, '\n', '\r'])
                || ((node.kind() == p::PHP_STRING && quote == '"') || quote == '`')
                    && text.contains('$')
            {
                return None;
            }
            Some((quote, closed))
        }
        p::PHP_NAME | j::JS_IDENTIFIER
            if raw.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') =>
        {
            None
        }
        p::PHP_NUMBER | j::JS_NUMBER | p::PHP_BOOLEAN | p::PHP_NULL => None,
        _ => return None,
    };
    Some(Edit {
        range,
        quote,
        mode: Mode::Scalar,
    })
}
