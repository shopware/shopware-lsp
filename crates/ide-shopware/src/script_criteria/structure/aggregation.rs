//! Required keys and literal values in AggregationParser::parseAggregation.
use swlsp_shopware_dal::request_criteria::TypedObject;
use swlsp_syntax::TextRange;
use swlsp_twig::{LiteralProperty, LiteralValue};

use super::{Choice, Properties, StructureIssue, check_value, invalid, require};
use crate::script_criteria::valid_aggregation_name;

pub(super) fn check(properties: &Properties, anchor: TextRange, issues: &mut Vec<StructureIssue>) {
    check_property(properties, "name", issues);
    let Some((kind, range)) = properties.get("type").and_then(LiteralProperty::string) else {
        require(properties, &["name", "type"], "Aggregation", anchor, issues);
        check_property(properties, "type", issues);
        return;
    };
    let Some(keys) = TypedObject::Aggregation.properties(&kind) else {
        if kind.is_empty() {
            check_property(properties, "type", issues);
        } else {
            invalid(Choice::AggregationType, &kind, range, None, issues);
        }
        return;
    };
    require(
        properties,
        keys.required,
        &format!("'{kind}' aggregation"),
        range,
        issues,
    );
    for &key in keys.required {
        if key != "name" {
            check_property(properties, key, issues);
        }
    }
    if kind == "histogram" {
        check_value(properties, "interval", Choice::HistogramInterval, issues);
    }
    if keys.accepts("sort") {
        // Both optional buckets use isset(), so null is equivalent to omission.
        for key in ["aggregation", "sort"] {
            if let Some((value, range)) = properties.get(key).and_then(LiteralProperty::literal)
                && !matches!(value, LiteralValue::Hash { .. } | LiteralValue::Null)
            {
                issues.push(StructureIssue::InvalidAggregationProperty {
                    property: key,
                    expected: "a hash or null",
                    range,
                });
            }
        }
    }
}

fn check_property(properties: &Properties, key: &'static str, issues: &mut Vec<StructureIssue>) {
    use LiteralValue::*;
    let Some((value, range)) = properties.get(key).and_then(LiteralProperty::literal) else {
        return;
    };
    let expected = match (key, value) {
        ("name", String(name)) if valid_aggregation_name(&name) => return,
        ("name", _) => "a non-empty, non-numeric name",
        ("aggregation", Hash { .. }) => return, // The nested hash has its own check.
        ("aggregation", _) => "a nested aggregation hash",
        ("filter", Array { empty: false } | Hash { empty: false }) => return,
        ("filter", _) => "a non-empty list of filters",
        ("ranges", Array { .. } | Hash { .. }) => return,
        ("ranges", _) => "a list of ranges",
        (_, String(text)) if !text.is_empty() => return,
        _ => "a non-empty string",
    };
    issues.push(StructureIssue::InvalidAggregationProperty {
        property: key,
        expected,
        range,
    });
}
