//! What decides whether customers see a record yet, read from the names that
//! Shopware and its extensions give such fields.

use swlsp_shopware_entityschema::{
    EntitySpec, FIELD_BOOL, FIELD_DATE, FIELD_DATE_TIME, FIELD_ENUM, FieldSpec,
};

/// A field that has to be true. `status` is the one of `product_review`.
const FLAGS: [&str; 6] = [
    "active",
    "approved",
    "enabled",
    "published",
    "status",
    "visible",
];

/// What `From`, `Until` and `To` follow, as in `validFrom` and `validUntil` of
/// `promotion`.
const PERIODS: [&str; 6] = [
    "active",
    "available",
    "publish",
    "published",
    "valid",
    "visible",
];

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Rule {
    Flag,
    /// Nobody sees the record before.
    Start,
    /// Nobody sees the record after.
    End,
}

/// A field that decides, and how.
#[derive(Clone)]
pub(super) struct Condition {
    pub(super) field: String,
    pub(super) rule: Rule,
    /// Whether it holds a day without a time.
    day: bool,
}

/// The conditions of an entity in the order of its fields.
pub(super) fn conditions(spec: &EntitySpec) -> Vec<Condition> {
    spec.fields.iter().filter_map(condition).collect()
}

fn condition(field: &FieldSpec) -> Option<Condition> {
    let name = field.property_name.as_str();
    let day = field.kind == FIELD_DATE;
    let rule = if field.kind == FIELD_BOOL && FLAGS.contains(&name) {
        Rule::Flag
    } else if day || field.kind == FIELD_DATE_TIME {
        date_rule(name)?
    } else {
        return None;
    };
    Some(Condition {
        field: name.to_owned(),
        rule,
        day,
    })
}

fn date_rule(name: &str) -> Option<Rule> {
    if is_publication(name) {
        return Some(Rule::Start);
    }
    if matches!(name, "expiresAt" | "expireDate" | "expirationDate") {
        return Some(Rule::End);
    }
    let period = |suffix: &str| {
        name.strip_suffix(suffix)
            .is_some_and(|name| PERIODS.contains(&name))
    };
    if period("From") {
        Some(Rule::Start)
    } else if period("Until") || period("To") {
        Some(Rule::End)
    } else {
        None
    }
}

/// Whether a date is the day customers know a record by.
pub(super) fn is_publication(name: &str) -> bool {
    matches!(
        name,
        "publishedAt" | "publishAt" | "publishDate" | "publicationDate"
    )
}

/// The fields that may decide too, but whose name does not say how: other
/// flags, dates and enums.
pub(super) fn undecided(spec: &EntitySpec) -> Vec<&str> {
    let kinds = [FIELD_BOOL, FIELD_DATE, FIELD_DATE_TIME, FIELD_ENUM];
    spec.fields
        .iter()
        .filter(|field| kinds.contains(&field.kind.as_str()) && condition(field).is_none())
        .map(|field| field.property_name.as_str())
        .filter(|name| !name.is_empty())
        .collect()
}

impl Condition {
    pub(super) fn describe(&self) -> String {
        let field = &self.field;
        match self.rule {
            Rule::Flag => format!("{field} is true"),
            Rule::Start => format!("{field} is empty or in the past"),
            Rule::End => format!("{field} is empty or in the future"),
        }
    }

    /// The variable with the time the field is compared with.
    pub(super) fn moment(&self) -> Option<&'static str> {
        match (self.rule, self.day) {
            (Rule::Flag, _) => None,
            (_, true) => Some("$today"),
            (_, false) => Some("$now"),
        }
    }

    /// The statement that adds the filter to `criteria`.
    pub(super) fn filter(&self, criteria: &str, indent: &str) -> String {
        let field = &self.field;
        let Some(moment) = self.moment() else {
            return format!("\n{indent}{criteria}->addFilter(new EqualsFilter('{field}', true));");
        };
        let bound = if self.rule == Rule::Start {
            "LTE"
        } else {
            "GTE"
        };
        format!(
            "
{indent}{criteria}->addFilter(new MultiFilter(MultiFilter::CONNECTION_OR, [
{indent}    new EqualsFilter('{field}', null),
{indent}    new RangeFilter('{field}', [RangeFilter::{bound} => {moment}]),
{indent}]));"
        )
    }
}

/// `a`, `a and b`, `a, b and c`.
pub(super) fn sentence(conditions: &[Condition]) -> String {
    let mut parts: Vec<String> = conditions.iter().map(Condition::describe).collect();
    let last = parts.pop().unwrap_or_default();
    if parts.is_empty() {
        last
    } else {
        format!("{} and {last}", parts.join(", "))
    }
}
