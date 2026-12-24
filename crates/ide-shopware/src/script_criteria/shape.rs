//! Classify the position inside RequestCriteriaBuilder's array syntax.
use swlsp_parser_twig::query;
use swlsp_shopware_dal::request_criteria::{Properties, TypedObject};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_twig::{LiteralCompletion, LiteralStep};

mod aggregation;

#[derive(Clone, Copy)]
pub(crate) enum ObjectHint {
    Type(TypedObject),
    Properties(TypedObject, Properties),
}

pub(super) enum Role {
    Typed(ObjectHint),
    Entity,
    EntityDefinition,
    Selection(String),
    Associations,
    Fields,
    SimpleSort,
    BucketSort,
    Names(&'static [&'static str], &'static str),
}

// RequestCriteriaBuilder::KNOWN_FIELDS.
const CRITERIA: &[&str] = &[
    "ids",
    "total-count-mode",
    "limit",
    "page",
    "includes",
    "excludes",
    "filter",
    "grouping",
    "post-filter",
    "query",
    "term",
    "sort",
    "aggregations",
    "associations",
    "fields",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choice {
    AggregationType,
    HistogramInterval,
    FilterType,
    MultiOperator,
    NotOperator,
    RangeKey,
    RelativeOperator,
    SortOrder,
}

impl Choice {
    pub(crate) fn values(self) -> &'static [&'static str] {
        match self {
            Self::AggregationType => TypedObject::Aggregation.types(),
            Self::HistogramInterval => {
                &["minute", "hour", "day", "week", "month", "quarter", "year"]
            }
            Self::FilterType => TypedObject::Filter.types(),
            Self::MultiOperator => &["AND", "OR"],
            Self::NotOperator => &["AND", "OR", "XOR"],
            Self::RangeKey => &["gte", "gt", "lte", "lt"],
            Self::RelativeOperator => &["gte", "gt", "lte", "lt", "eq", "neq"],
            Self::SortOrder => &["ASC", "DESC"],
        }
    }
}

pub(super) enum Object {
    Aggregation,
    Filter,
    SimpleFilter,
    Sorting,
    ScoredQuery,
}

pub(super) fn object(steps: &[LiteralStep], hash: &SyntaxNode) -> Option<Object> {
    use LiteralStep::{Element, Key};
    if let [Key(name)] = steps
        && matches!(name.as_str(), "filter" | "post-filter")
    {
        return Some(Object::SimpleFilter);
    }
    let [Key(name), Element, rest @ ..] = steps else {
        return None;
    };
    match (name.as_str(), rest) {
        ("aggregations", path) => aggregation::object(path, hash),
        ("sort", []) => Some(Object::Sorting),
        ("query", []) => Some(Object::ScoredQuery),
        ("query", [Key(key), tail @ ..]) if key == "query" => filter_object(tail, hash),
        ("filter" | "post-filter", path) => filter_object(path, hash),
        _ => None,
    }
}

// Only a compound filter consumes its queries. A dynamic or unknown
// parent type cannot establish that the nested hashes are filters.
fn filter_object(path: &[LiteralStep], hash: &SyntaxNode) -> Option<Object> {
    if !filter_path(path).is_empty() {
        return None;
    }
    let mut parent = hash.clone();
    for _ in path.as_chunks::<2>().0 {
        parent = query::hash_at(&parent.parent()?)?;
        let (kind, _) = swlsp_twig::literal_properties(&parent)?
            .get("type")?
            .string()?;
        if !TypedObject::Filter.properties(&kind)?.accepts("queries") {
            return None;
        }
    }
    Some(Object::Filter)
}

pub(super) fn classify(steps: &[LiteralStep], position: &LiteralCompletion) -> Option<Role> {
    use LiteralStep::{Element, Key};
    use Role::*;
    let key = position.key_hash.is_some();
    let [Key(name), rest @ ..] = steps else {
        return (steps.is_empty() && key).then_some(Names(CRITERIA, "Search criteria"));
    };
    match (name.as_str(), rest, key) {
        ("associations", [], true) => Some(Associations),
        ("includes" | "excludes", [], true) => Some(Entity),
        ("includes" | "excludes", [Key(entity), Element], false) => Some(Selection(entity.clone())),
        ("total-count-mode", [], false) => {
            Some(Names(&["none", "exact", "next-pages"], "Total count mode"))
        }
        ("fields" | "grouping", [Element], false) => Some(Fields),
        ("filter" | "post-filter", [], true) => Some(Fields),
        ("filter" | "post-filter", [Element, path @ ..], _) => filter(path, position),
        ("query", [Element], true) => {
            Some(Names(&["query", "score", "scoreField"], "Scored query"))
        }
        ("query", [Element, Key(name)], false) if name == "scoreField" => Some(Fields),
        ("query", [Element, Key(name), path @ ..], _) if name == "query" => filter(path, position),
        ("sort", [], false) => Some(SimpleSort),
        ("sort", [Element], true) => Some(Names(
            &["field", "order", "naturalSorting", "type"],
            "Sorting",
        )),
        ("sort", [Element, Key(name)], false) => match name.as_str() {
            "field" => Some(Fields),
            "order" => Some(Names(Choice::SortOrder.values(), "Sort direction")),
            "type" => Some(Names(&["count"], "Sort type")),
            _ => None,
        },
        ("aggregations", [Element, path @ ..], _) => aggregation::classify(path, position),
        _ => None,
    }
}

fn filter_path(mut path: &[LiteralStep]) -> &[LiteralStep] {
    use LiteralStep::{Element, Key};
    while let [Key(name), Element, rest @ ..] = path
        && name == "queries"
    {
        path = rest;
    }
    path
}

fn filter(path: &[LiteralStep], position: &LiteralCompletion) -> Option<Role> {
    use LiteralStep::Key;
    use Role::*;
    let path = filter_path(path);
    if let Some(hash) = &position.key_hash {
        return match path {
            [] => {
                let values = query::hash_string_map(hash);
                let Some(kind) = values.get("type") else {
                    return Some(Names(
                        &[
                            "type",
                            "field",
                            "value",
                            "queries",
                            "operator",
                            "parameters",
                        ],
                        "Filter",
                    ));
                };
                match TypedObject::Filter.properties(kind) {
                    Some(keys) => Some(Typed(ObjectHint::Properties(TypedObject::Filter, keys))),
                    None => Some(Names(&["type", "field", "value"], "Filter")),
                }
            }
            [Key(name)] if name == "parameters" => {
                let filter = query::hash_at(&hash.parent()?)?;
                let values = query::hash_string_map(&filter);
                match values.get("type").map(String::as_str) {
                    Some("since" | "until") => Some(Names(&["operator"], "Relative date filter")),
                    Some("range") | None => Some(Names(Choice::RangeKey.values(), "Range filter")),
                    _ => None,
                }
            }
            _ => None,
        };
    }
    if let [Key(parameters), Key(operator)] = path
        && parameters == "parameters"
        && operator == "operator"
    {
        return Some(Names(
            Choice::RelativeOperator.values(),
            "Relative date comparison",
        ));
    }
    let [Key(name)] = path else { return None };
    match name.as_str() {
        "field" => Some(Fields),
        "type" => Some(Typed(ObjectHint::Type(TypedObject::Filter))),
        "operator" => {
            let hash = query::hash_at(&position.expression.node_at(position.range.start())?)?;
            let values = query::hash_string_map(&hash);
            let choice = match values.get("type").map(String::as_str) {
                Some("not") => Choice::NotOperator,
                Some("multi") | None => Choice::MultiOperator,
                _ => return None,
            };
            Some(Names(choice.values(), "Filter operator"))
        }
        _ => None,
    }
}
