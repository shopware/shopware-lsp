//! Rules for complete criteria objects accepted by RequestCriteriaBuilder
//! and its filter and aggregation parsers. A dynamic value still supplies its property.
use std::collections::BTreeMap;

use swlsp_shopware_dal::request_criteria::TypedObject;
use swlsp_suggestion::{Case, unique_closest_by};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};
use swlsp_twig::{LiteralProperty, literal_properties};

use super::shape::{Choice, Object};

mod aggregation;
mod value;

type Properties = BTreeMap<String, LiteralProperty>;

pub(crate) enum StructureIssue {
    UnknownAggregation {
        name: String,
        range: TextRange,
        suggestion: Option<String>,
    },
    Missing {
        subject: String,
        properties: Vec<&'static str>,
        range: TextRange,
    },
    EmptyRange(TextRange),
    InvalidAggregationProperty {
        property: &'static str,
        expected: &'static str,
        range: TextRange,
    },
    InvalidValue {
        filter: String,
        property: String,
        expected: &'static str,
        actual: &'static str,
        range: TextRange,
    },
    Invalid {
        choice: Choice,
        value: String,
        range: TextRange,
        suggestion: Option<&'static str>,
    },
}

pub(super) fn check(kind: Object, hash: &SyntaxNode, issues: &mut Vec<StructureIssue>) {
    let Some(properties) = literal_properties(hash) else {
        return;
    };
    // Without a type literal, the object itself is the missing property's owner.
    let anchor = hash.range_trimmed_trivia();
    match kind {
        Object::Aggregation => aggregation::check(&properties, anchor, issues),
        Object::Sorting => {
            require(&properties, &["field"], "Sorting", anchor, issues);
            check_value(&properties, "order", Choice::SortOrder, issues);
        }
        Object::ScoredQuery => require(&properties, &["query"], "Scored query", anchor, issues),
        Object::Filter => check_filter(&properties, anchor, issues),
        Object::SimpleFilter => {
            for (field, property) in &properties {
                // PHP can interpret quoted numeric keys as a list of filters.
                if !field.bytes().all(|byte| byte.is_ascii_digit()) {
                    value::check("shorthand", field, property, issues);
                }
            }
        }
    }
}

fn require(
    properties: &Properties,
    required: &[&'static str],
    subject: &str,
    range: TextRange,
    issues: &mut Vec<StructureIssue>,
) {
    let missing: Vec<_> = required
        .iter()
        .copied()
        .filter(|name| !properties.contains_key(*name))
        .collect();
    if !missing.is_empty() {
        issues.push(StructureIssue::Missing {
            subject: subject.to_owned(),
            properties: missing,
            range,
        });
    }
}

fn check_filter(properties: &Properties, anchor: TextRange, issues: &mut Vec<StructureIssue>) {
    let Some(property) = properties.get("type") else {
        require(properties, &["type"], "Filter", anchor, issues);
        return;
    };
    let Some((kind, range)) = property.string() else {
        return;
    };
    let Some(keys) = TypedObject::Filter.properties(&kind) else {
        invalid(Choice::FilterType, &kind, range, None, issues);
        return;
    };
    if keys.accepts("operator") {
        let choice = if kind == "multi" {
            Choice::MultiOperator
        } else {
            Choice::NotOperator
        };
        check_value(properties, "operator", choice, issues);
    }
    if keys.required.is_empty() {
        return;
    }
    require(
        properties,
        keys.required,
        &format!("'{kind}' filter"),
        range,
        issues,
    );
    if keys.accepts("value")
        && let Some(property) = properties.get("value")
    {
        value::check(&kind, "value", property, issues);
    }
    if !keys.accepts("parameters") {
        return;
    }
    let Some(parameters) = properties.get("parameters") else {
        return;
    };
    let Some(values) = value::parameters(&kind, parameters, issues) else {
        return;
    };
    if kind != "range" {
        require(
            &values,
            &["operator"],
            &format!("'{kind}' parameters"),
            parameters.key_range,
            issues,
        );
        check_value(&values, "operator", Choice::RelativeOperator, issues);
    } else if values.is_empty() {
        issues.push(StructureIssue::EmptyRange(parameters.key_range));
    } else {
        for (key, property) in &values {
            if !Choice::RangeKey.values().contains(&key.as_str()) {
                invalid(
                    Choice::RangeKey,
                    key,
                    property.key_range,
                    Some(&values),
                    issues,
                );
            } else {
                value::check(&kind, key, property, issues);
            }
        }
    }
}

fn check_value(
    properties: &Properties,
    key: &str,
    choice: Choice,
    issues: &mut Vec<StructureIssue>,
) {
    let Some((value, range)) = properties.get(key).and_then(LiteralProperty::string) else {
        return;
    };
    // NotFilter passes through MultiFilter's constructor, which trims.
    let name = if choice == Choice::NotOperator {
        value.trim()
    } else {
        &value
    };
    if !choice
        .values()
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(name))
    {
        invalid(choice, &value, range, None, issues);
    }
}

fn invalid(
    choice: Choice,
    value: &str,
    range: TextRange,
    siblings: Option<&Properties>,
    issues: &mut Vec<StructureIssue>,
) {
    // An empty literal is commonly where the user is requesting completion.
    if range.is_empty() {
        return;
    }
    let suggestion = choice.correction(value).filter(|key| {
        siblings.is_none_or(|map| {
            !map.contains_key(*key) && !map.get(value).is_some_and(LiteralProperty::is_shorthand)
        })
    });
    issues.push(StructureIssue::Invalid {
        choice,
        value: value.to_owned(),
        range,
        suggestion,
    });
}

impl Choice {
    fn correction(self, value: &str) -> Option<&'static str> {
        let values = self.values();
        if let Some(known) = values
            .iter()
            .find(|name| name.eq_ignore_ascii_case(value.trim()))
        {
            return Some(known);
        }
        // Do not turn an unsupported logical operation into a different one.
        if self == Self::MultiOperator && value.eq_ignore_ascii_case("XOR") {
            return None;
        }
        if self == Self::SortOrder {
            if value.eq_ignore_ascii_case("ascending") {
                return Some("ASC");
            }
            if value.eq_ignore_ascii_case("descending") {
                return Some("DESC");
            }
        }
        unique_closest_by(
            value,
            values.iter().copied(),
            Case::AsciiInsensitive,
            1,
            |s| s,
        )
    }
}
