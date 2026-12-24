//! Only direct equality arguments represent the filter value. Skip strings
//! inside computed arguments and fragments of array expressions.
use super::choices::{ChoiceIssue, Filter};
use super::php::FilterKind;
use swlsp_lsp::{Context, TextDocument};
use swlsp_parser_js::{
    query as js,
    syntax::{JS_ARRAY, JS_NUMBER, JS_STRING, JS_UNARY_EXPRESSION},
};
use swlsp_parser_php::{query as php, syntax::*};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

pub(crate) struct Values {
    call: SyntaxNode,
    pub value: Option<SyntaxNode>,
    pub many: bool,
}

impl Values {
    pub fn php(literal: &SyntaxNode, kind: FilterKind) -> Option<Self> {
        let call = literal
            .ancestors()
            .find(|node| node.kind() == PHP_OBJECT_CREATION)?;
        let many = match kind {
            FilterKind::Equals => false,
            FilterKind::EqualsAny => true,
            FilterKind::Other => return None,
        };
        let mut args = php::arguments(&call);
        let first = args.next()?;
        let second = args.next();
        if args.next().is_some()
            || std::iter::once(&first)
                .chain(second.as_ref())
                .any(|arg| arg.child_token_of_kind(TK_ELLIPSIS).is_some())
        {
            return None;
        }
        let index = match (
            php::argument_name(&first).as_str(),
            second.as_ref().map(php::argument_name).as_deref(),
        ) {
            ("value", Some("field")) => 0,
            ("" | "field", Some("value")) | ("", Some("") | None) => 1,
            _ => return None,
        };
        let value = php::argument_expression(&call, index);
        Some(Self { call, value, many })
    }

    pub fn js(literal: &SyntaxNode) -> Option<Self> {
        let call = js::call_at(literal)?;
        let many = match js::call_name(&call)?.as_str() {
            "Criteria.equals" => false,
            "Criteria.equalsAny" => true,
            _ => return None,
        };
        let value = if let Some(argument) = js::argument(&call, 1) {
            let value = argument.first_child()?;
            if argument.range_trimmed_trivia() != value.range_trimmed_trivia() {
                return None;
            }
            Some(value)
        } else {
            None
        };
        Some(Self { call, value, many })
    }

    pub fn check(
        &self,
        ctx: &Context,
        document: &TextDocument,
        filter: &Filter<'_>,
        mut report: impl FnMut(ChoiceIssue),
    ) {
        let span = self.call.range_trimmed_trivia();
        if document
            .parse_errors()
            .iter()
            .any(|e| span.contains_inclusive(e.range.start()))
        {
            return;
        }
        self.visit(ctx, |node| {
            if let Some(issue) = scalar(document.source(), node, filter) {
                report(issue);
            }
        });
    }

    /// Share the same direct expressions with the completion provider. In
    /// particular a fragment of a concatenation must never receive an edit.
    pub fn visit(&self, ctx: &Context, mut visit: impl FnMut(&SyntaxNode)) {
        let Some(value) = &self.value else {
            return;
        };
        if !self.many {
            visit(value);
            return;
        }
        match value.kind() {
            JS_ARRAY => {
                for item in value
                    .children()
                    .take_while(|_| !ctx.is_cancelled())
                    .filter(js::is_direct_array_item)
                {
                    visit(&item);
                }
            }
            PHP_ARRAY => {
                // Key collisions and unpacking can overwrite earlier entries.
                let items = php::array_items(value);
                if items.iter().any(|item| {
                    php::array_item_key(item).is_some()
                        || item.child_token_of_kind(TK_ELLIPSIS).is_some()
                }) {
                    return;
                }
                for item in items
                    .into_iter()
                    .take_while(|_| !ctx.is_cancelled())
                    .filter_map(|item| php::array_item_value(&item))
                {
                    visit(&item);
                }
            }
            _ => {}
        }
    }
}

fn scalar(source: &str, node: &SyntaxNode, filter: &Filter<'_>) -> Option<ChoiceIssue> {
    let range = node.range_trimmed_trivia();
    let raw = source.get(usize::from(range.start())..usize::from(range.end()))?;
    match node.kind() {
        PHP_STRING | JS_STRING => {
            let quote = raw.chars().next()?;
            if !matches!(quote, '\'' | '"' | '`') {
                return None;
            }
            let value = raw.strip_prefix(quote)?.strip_suffix(quote)?;
            if value.contains(quote)
                || (node.kind() == PHP_STRING && quote == '"' && value.contains('$'))
                || (quote == '`' && value.contains('$'))
            {
                return None;
            }
            filter.check(value, range, true)
        }
        PHP_NUMBER | JS_NUMBER | PHP_UNARY_EXPRESSION | JS_UNARY_EXPRESSION => {
            let unsigned = raw.strip_prefix(['-', '+']).unwrap_or(raw);
            if unsigned.starts_with('0')
                && unsigned.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
            {
                return None;
            }
            if !raw.parse::<f64>().ok()?.is_finite() {
                return None;
            }
            filter.check(raw, range, false)
        }
        _ => None,
    }
}
