//! A literal or empty lookup argument in the live script.
use std::rc::Rc;

use swlsp_parser_twig::{query, syntax::*};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

use super::{COLLECTION, ResultSet, Results, ScriptAggregation, callee, member, plain_name};
use crate::PhpAccessResolver;
use crate::inference::without_null;
use crate::literal_completion::completion_token;
use crate::literal_value::{literal_string, value_node};
use crate::macros::direct_child;

pub struct ScriptAggregationLookup {
    pub range: TextRange,
    pub quoted: bool,
    pub results: Rc<Results>,
}

impl ScriptAggregationLookup {
    pub fn selected(&self, source: &str) -> Option<&ScriptAggregation> {
        self.results
            .get(source.get(usize::from(self.range.start())..usize::from(self.range.end()))?)
    }
}

fn argument_range(call: &SyntaxNode, cursor: TextSize) -> Option<(TextRange, bool)> {
    let arguments = direct_child(call, TWIG_ARGUMENTS)?;
    if let Some(argument) = query::call_argument(call, 0, "name") {
        let literal = value_node(&argument).filter(|node| node.kind() == TWIG_LITERAL_STRING)?;
        let range = direct_child(&literal, TWIG_LITERAL_STRING_INNER)?.text_range();
        return (range.contains_inclusive(cursor) && query::string_is_static(&literal))
            .then_some((range, true));
    }
    let open_end = arguments
        .child_token_of_kind(TK_OPEN_PARENTHESIS)?
        .text_range()
        .end();
    let close_start = arguments
        .child_token_of_kind(TK_CLOSE_PARENTHESIS)
        .map(|close| close.text_range().start());
    if cursor < open_end || close_start.is_some_and(|close| cursor > close) {
        return None;
    }
    let mut items = query::list_items(&arguments);
    match (items.next(), items.next()) {
        (None, _) => Some((TextRange::empty(cursor), false)),
        (Some(named), None)
            if named.kind() == TWIG_NAMED_ARGUMENT
                && named
                    .child_token_of_kind(TK_WORD)
                    .is_some_and(|token| token.text() == "name")
                && direct_child(&named, TWIG_EXPRESSION).is_none()
                && named
                    .child_token_of_kinds(&[TK_COLON, TK_EQUAL])
                    .is_some_and(|sep| cursor >= sep.text_range().end()) =>
        {
            Some((TextRange::empty(cursor), false))
        }
        _ => None,
    }
}

impl ScriptAggregationLookup {
    /// Resolve only the literal (or empty argument) at the cursor. Do not
    /// treat another collection's get(), or a bucket key, as a result name.
    pub fn at(
        php: &swlsp_php::PhpIndex,
        twig: &crate::TwigIndexer,
        path: &str,
        root: &SyntaxNode,
        offset: u32,
        cancelled: impl Fn() -> bool,
    ) -> Option<Self> {
        let cursor = TextSize::from(offset);
        let call = query::function_call_at(&completion_token(root, cursor)?.parent()?)?;
        let accessor = callee(&call)?;
        if member(&accessor)? != "get" || cancelled() || !twig.is_app_script(path) {
            return None;
        }
        let (range, quoted) = argument_range(&call, cursor)?;
        let resolver = PhpAccessResolver::new(Some(php), Some(twig)).for_document(root);
        let results = resolver.lookup_results(path, root, &accessor, cancelled)?;
        Some(Self {
            range,
            quoted,
            results: results.names,
        })
    }
}

/// A complete get() argument, as opposed to a completion position.
pub(super) fn literal_key(call: &SyntaxNode) -> Option<(String, TextRange)> {
    let arguments = direct_child(call, TWIG_ARGUMENTS)?;
    arguments.child_token_of_kind(TK_CLOSE_PARENTHESIS)?;
    let argument = query::call_argument(call, 0, "name")?;
    let (name, range) = literal_string(&value_node(&argument)?)?;
    (plain_name(&name) && query::list_items(&arguments).nth(1).is_none()).then_some((name, range))
}

impl PhpAccessResolver<'_> {
    pub(super) fn lookup_results(
        &self,
        path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
        cancelled: impl Fn() -> bool,
    ) -> Option<ResultSet> {
        // Trace the expression first so unrelated get() calls do not
        // trigger PHP type inference during document diagnostics.
        let results = self.aggregation_results(path, root, accessor, cancelled)?;
        let receiver = self.accessor_receiver_type(path, root, accessor);
        (without_null(&receiver).name() == COLLECTION).then_some(results)
    }

    pub(in crate::script_repository) fn unknown_aggregation(
        &self,
        path: &str,
        root: &SyntaxNode,
        call: &SyntaxNode,
        cancelled: impl Fn() -> bool,
    ) -> Option<ScriptAggregationLookup> {
        let accessor = callee(call)?;
        if member(&accessor)? != "get" {
            return None;
        }
        let (name, range) = literal_key(call)?;
        let results = self.lookup_results(path, root, &accessor, cancelled)?;
        if !results.complete || results.names.is_empty() || results.names.contains_key(&name) {
            return None;
        }
        Some(ScriptAggregationLookup {
            range,
            quoted: true,
            results: results.names,
        })
    }
}
