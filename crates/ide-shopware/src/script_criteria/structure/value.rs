//! Literal constraints from QueryStringParser, RangeFilter and
//! RequestCriteriaBuilder::parseSimpleFilter.
use swlsp_twig::{LiteralProperty, LiteralValue, literal_properties};

use super::{Properties, StructureIssue};

pub(super) fn check(
    filter: &str,
    key: &str,
    property: &LiteralProperty,
    issues: &mut Vec<StructureIssue>,
) {
    use LiteralValue::*;
    let Some((value, range)) = property.literal() else {
        return;
    };
    let empty_string = matches!(&value, String(text) if text.is_empty());
    let collection = matches!(value, Array { .. } | Hash { .. });
    let expected = match filter {
        "equals" if collection => "a scalar or null",
        "contains" | "shorthand" if collection || empty_string || matches!(value, Null) => {
            "a non-empty string, number or boolean"
        }
        "prefix" | "suffix" if collection || empty_string => {
            "a non-empty string, number, boolean or null"
        }
        "since" | "until" if empty_string || !matches!(value, String(_)) => {
            "a date interval string such as 'P1D'"
        }
        "range" if collection || empty_string || matches!(value, Boolean) => {
            "a number, non-empty string or null"
        }
        "equalsAny" | "equalsAll" => match &value {
            Array { empty: true } | Hash { empty: true } => "at least one value",
            // PHP's array_filter(explode('|', $values)) drops both '' and
            // '0'. Zero as a number or an array member is still valid.
            String(text) if text.split('|').all(|part| matches!(part, "" | "0")) => {
                "at least one value after splitting on '|' and removing empty strings and '0'"
            }
            Array { .. } | Hash { .. } => {
                if let Some(range) = property.nested_collection_range() {
                    issues.push(StructureIssue::InvalidValue {
                        filter: filter.to_owned(),
                        property: key.to_owned(),
                        expected: "scalar or null entries",
                        actual: "a nested collection",
                        range,
                    });
                }
                return;
            }
            _ => return,
        },
        _ => return,
    };
    issues.push(StructureIssue::InvalidValue {
        filter: filter.to_owned(),
        property: key.to_owned(),
        expected,
        actual: describe(&value),
        range,
    });
}

pub(super) fn parameters(
    filter: &str,
    property: &LiteralProperty,
    issues: &mut Vec<StructureIssue>,
) -> Option<Properties> {
    if let Some(hash) = property.hash() {
        return literal_properties(&hash);
    }
    let (value, range) = property.literal()?;
    // [] and {} both reach PHP as an empty array. Report missing keys
    // consistently for either spelling.
    if matches!(value, LiteralValue::Array { empty: true }) {
        return Some(Properties::new());
    }
    issues.push(StructureIssue::InvalidValue {
        filter: filter.to_owned(),
        property: "parameters".to_owned(),
        expected: if filter == "range" {
            "a hash of comparisons such as {gte: 1}"
        } else {
            "a hash with an 'operator' key"
        },
        actual: describe(&value),
        range,
    });
    None
}

fn describe(value: &LiteralValue) -> &'static str {
    match value {
        LiteralValue::Null => "null",
        LiteralValue::Boolean => "a boolean",
        LiteralValue::Number => "a number",
        LiteralValue::String(text) if text.is_empty() => "an empty string",
        LiteralValue::String(_) => "a string",
        LiteralValue::Array { empty: true } => "an empty array",
        LiteralValue::Array { .. } => "an array",
        LiteralValue::Hash { empty: true } => "an empty hash",
        LiteralValue::Hash { .. } => "a hash",
    }
}
