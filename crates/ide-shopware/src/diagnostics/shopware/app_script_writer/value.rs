//! Check only literals whose runtime shape is known. A null field value can
//! depend on the write context, required flags, inheritance and defaults.
use super::{VALUE, has_errors, warning};
use serde_json::json;
use swlsp_ide::inspections::rewrite_node_fix;
use swlsp_lsp::{Context, Problem, TextDocument};
use swlsp_shopware_dal::{Definition, Field, WriteType};
use swlsp_twig::{LiteralProperty, LiteralResolver, LiteralValue, ResolvedLiteral};

pub(super) fn check<'a>(
    ctx: &Context,
    document: &TextDocument,
    definition: &Definition,
    field: &'a Field,
    property: &LiteralProperty,
    literals: &LiteralResolver,
    choices: &mut super::choice::Checks<'a>,
) -> Option<Problem> {
    use LiteralValue::*;
    let kind = field.write_type();
    if kind.is_none() && field.write_options.is_none() {
        return None;
    }
    let literal = literals.resolve(property)?;
    let range = literal.source_range();
    if matches!(literal.value, Null) || has_errors(document, range) {
        return None;
    }
    let allowed = choices.allowed(ctx, field);
    if let Some(allowed) = allowed
        && let Some(problem) = super::choice::check(document, definition, field, &literal, allowed)
    {
        return Some(problem);
    }
    let kind = kind?;
    let expected = match (kind, &literal.value) {
        (WriteType::Boolean, Boolean)
        | (WriteType::String, String(_))
        | (WriteType::Numeric, Number { .. })
        | (WriteType::Integer, Number { integer: true })
        | (WriteType::ToOne, Hash { .. } | Array { empty: true }) => return None,
        (WriteType::Numeric, String(value)) if may_be_numeric(value) => return None,
        (WriteType::ToMany, Hash { .. } | Array { .. }) => {
            let item = literals.first_matching_item(
                &literal,
                |value| !matches!(value, Hash { .. } | Array { empty: true }),
                || ctx.is_cancelled(),
            )?;
            if has_errors(document, item.source_range()) {
                return None;
            }
            return Some(problem(
                definition,
                field,
                "a map for each associated row",
                &item,
            ));
        }
        (WriteType::ToMany, _) => "a collection of associated rows",
        (WriteType::ToOne, _) => "a single associated row",
        (WriteType::Boolean, _) => "a boolean",
        (WriteType::Integer, _) => "an integer",
        (WriteType::Numeric, _) => "a number or numeric string",
        (WriteType::String, _) => "a string",
    };
    let mut issue = problem(definition, field, expected, &literal);
    if literal.range == range
        && let Some(text) = document
            .source()
            .get(usize::from(range.start())..usize::from(range.end()))
        && let Some(value) = replacement(kind, &literal.value, text)
        && allowed.is_none_or(|set| set.allows_integer_text(value))
    {
        issue
            .fixes
            .push(rewrite_node_fix(format!("Use {value}"), text, value, false));
    }
    Some(issue)
}

fn problem(
    definition: &Definition,
    field: &Field,
    expected: &str,
    literal: &ResolvedLiteral,
) -> Problem {
    let actual = literal.value.description();
    let mut issue = warning(
        VALUE,
        literal.range,
        format!(
            "Field '{}.{}' expects {expected}, got {actual}.",
            definition.name, field.name
        ),
    );
    issue.payload = Some(json!({
        "entity":definition.name, "field":field.name, "expected":expected, "actual":actual
    }));
    issue
}

// FloatField uses PHP's is_numeric. Leave escapes to Twig and exclude
// spellings such as NaN and Inf accepted by Rust's float parser.
fn may_be_numeric(value: &str) -> bool {
    value.contains('\\')
        || (value.bytes().any(|byte| byte.is_ascii_digit())
            && value.trim_ascii().parse::<f64>().is_ok())
}

fn replacement<'a>(kind: WriteType, value: &'a LiteralValue, text: &str) -> Option<&'a str> {
    match (kind, value) {
        (WriteType::Boolean, LiteralValue::String(s)) if matches!(s.as_str(), "true" | "false") => {
            Some(s)
        }
        (WriteType::Boolean, LiteralValue::Number { .. }) if text == "1" => Some("true"),
        (WriteType::Boolean, LiteralValue::Number { .. }) if text == "0" => Some("false"),
        (WriteType::Integer, LiteralValue::String(s)) => {
            // Twig parses the unsigned token before applying the minus.
            let n = s.parse::<i64>().ok()?;
            (n != i64::MIN && n.to_string() == *s).then_some(s)
        }
        _ => None,
    }
}
