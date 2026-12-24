//! Writer values obey the serializer's types as well as its allowed set.
use swlsp_lsp::{Problem, TextDocument};
use swlsp_shopware_dal::{Definition, Field, WriteChoice};
use swlsp_twig::{LiteralValue, ResolvedLiteral};

use super::CHOICE;
pub(super) use crate::dal_criteria::choices::Checks;
use crate::dal_criteria::{choices::ChoiceIssue, options::ResolvedOptions};
use crate::inspections::CHANGE_WRITER_CHOICE;

pub(super) fn check(
    document: &TextDocument,
    definition: &Definition,
    field: &Field,
    literal: &ResolvedLiteral,
    set: &ResolvedOptions,
) -> Option<Problem> {
    let range = literal.source_range();
    let raw = document
        .source()
        .get(usize::from(range.start())..usize::from(range.end()))?;
    let enumeration = field.type_ == "EnumField";
    // The ordinary type diagnostic owns mismatches on StringField,
    // IntField and FloatField. EnumField has its own backing type.
    let matches = match &literal.value {
        LiteralValue::String(s) if s.contains('\\') => return None,
        LiteralValue::String(s) if field.type_ == "FloatField" => {
            set.allows_float(s.trim_ascii().parse::<f64>().ok()?)
        }
        LiteralValue::String(s) if enumeration || field.type_ == "StringField" => {
            // StringFieldSerializer can normalize a blank string to null.
            if !enumeration && s.trim_ascii().is_empty() {
                return None;
            }
            set.values
                .iter()
                .any(|v| matches!(v,WriteChoice::String(name) if name==s))
        }
        LiteralValue::Number { .. } if field.type_ == "FloatField" => {
            set.allows_float(raw.parse().ok()?)
        }
        LiteralValue::Number { integer: true } if enumeration || field.type_ == "IntField" => {
            let n = raw.parse::<i64>().ok()?;
            set.values.contains(&WriteChoice::Integer(n))
        }
        _ if enumeration => false,
        _ => return None,
    };
    if matches {
        return None;
    }
    let text = match &literal.value {
        LiteralValue::String(value) if literal.range == range => Some(value.as_str()),
        _ => None,
    };
    let issue = ChoiceIssue::new(definition, field, set, literal.range, text);
    Some(super::super::dal_field::choice_problem(
        document,
        CHOICE,
        CHANGE_WRITER_CHOICE,
        issue,
    ))
}
