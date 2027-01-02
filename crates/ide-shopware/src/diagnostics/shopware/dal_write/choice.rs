//! Values of enum fields and fields with strict choices.
use serde_json::json;
use swlsp_ide::inspections::rewrite_node_fix;
use swlsp_lsp::{Context, Problem, RuleSpec};
use swlsp_parser_php::syntax::*;
use swlsp_php_types::{Kind, Type};
use swlsp_shopware_dal::{Definition, Field, WriteChoice, WriteOptions};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use super::super::dal_field::choice_problem;
use super::super::util::has_errors;
use super::fields::Scope;
use crate::dal_criteria::choices::ChoiceIssue;
use crate::dal_criteria::options::ResolvedOptions;
use crate::inspections::CHANGE_FILTER_CHOICE;

pub(super) const CHOICE: RuleSpec = RuleSpec::warning(
    "shopware.dal.invalid-write-choice",
    "Write one of the values shown in the warning: Shopware rejects any other. An enum field takes the backing value, not the case. The quick fixes correct a close spelling in a quoted string and add ->value to an enum case.",
)
.exceptions("Checks enum fields and fields with strict choices, in the same rows as shopware.dal.unknown-write-field. Literals, constants and enum values are followed when their value is known. Reports a value only when every type it can have is wrong. Leaves null, blank strings, choices that Shopware does not enforce and incomplete lists alone.");

pub(super) fn check<'d>(
    ctx: &Context,
    scope: &Scope<'d>,
    definition: &Definition,
    field: &'d Field,
    value: &SyntaxNode,
) -> Option<Problem> {
    let options = field.write_options.as_deref()?;
    let mut choices = scope.choices.borrow_mut();
    let set = choices.allowed(ctx, field)?;
    if has_errors(scope.document, value.text_range()) {
        return None;
    }
    let ty = scope.type_of(value)?;
    if !rejected(field, set, &ty) {
        return None;
    }
    let range = value.range_trimmed_trivia();
    let text = (value.kind() == PHP_STRING).then(|| ty.name());
    let mut problem = choice_problem(
        scope.document,
        CHOICE.code,
        CHANGE_FILTER_CHOICE,
        ChoiceIssue::new(definition, field, set, range, text),
    );
    if let WriteOptions::Enum { class, .. } = options
        && ty.kind() == Kind::Object
        && same_class(ty.name(), class)
    {
        problem
            .message
            .push_str(" Pass the value of the enum, not the case.");
        problem.payload = Some(json!({
            "entity": definition.name, "field": field.name, "enum": class,
        }));
        if matches!(value.kind(), PHP_MEMBER_ACCESS | PHP_VARIABLE)
            && let Some(raw) = scope
                .document
                .source()
                .get(usize::from(range.start())..usize::from(range.end()))
        {
            problem.fixes.push(rewrite_node_fix(
                format!("Use {raw}->value"),
                raw,
                format!("{raw}->value"),
                false,
            ));
        }
    }
    Some(problem)
}

fn same_class(left: &str, right: &str) -> bool {
    left.trim_start_matches('\\')
        .eq_ignore_ascii_case(right.trim_start_matches('\\'))
}

/// Whether the serializer certainly rejects every value of the type. Values
/// of a wrong type belong to `shopware.dal.invalid-write-value`, except for
/// an enum field, which has no type of its own there.
fn rejected(field: &Field, set: &ResolvedOptions, ty: &Type) -> bool {
    let enumeration = field.type_ == "EnumField";
    let strings = matches!(set.values.first(), Some(WriteChoice::String(_)));
    match ty.kind() {
        Kind::Union => {
            let mut parts = ty
                .arguments()
                .iter()
                .filter(|part| part.kind() != Kind::Null)
                .peekable();
            parts.peek().is_some() && parts.all(|part| rejected(field, set, part))
        }
        Kind::LiteralString | Kind::LiteralInt | Kind::LiteralFloat => {
            let text = ty.name();
            // The stored type keeps the escapes of the source. A blank
            // string becomes null, like a missing value.
            if ty.kind() == Kind::LiteralString
                && (text.contains('\\') || text.trim_ascii().is_empty())
            {
                return false;
            }
            if field.type_ == "FloatField" {
                return text
                    .trim_ascii()
                    .parse::<f64>()
                    .is_ok_and(|number| !set.allows_float(number));
            }
            let Some(choice) = WriteChoice::literal(ty) else {
                return false;
            };
            let comparable = match choice {
                WriteChoice::String(_) => strings,
                WriteChoice::Integer(_) => !strings,
                _ => false,
            };
            (enumeration || comparable) && !set.values.contains(&choice)
        }
        Kind::Int => enumeration && strings,
        Kind::String | Kind::ClassString => enumeration && !strings,
        Kind::Object => enumeration && !ty.name().is_empty(),
        Kind::Bool
        | Kind::True
        | Kind::False
        | Kind::Float
        | Kind::Array
        | Kind::NonEmptyArray
        | Kind::List
        | Kind::NonEmptyList
        | Kind::ArrayShape => enumeration,
        _ => false,
    }
}
