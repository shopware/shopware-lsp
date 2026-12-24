//! AggregationParser accepts one nested aggregation per bucket. Its
//! filters use QueryStringParser, while its sort is a single hash.
use swlsp_parser_twig::query;
use swlsp_shopware_dal::request_criteria::TypedObject;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_twig::{LiteralCompletion, LiteralStep, literal_properties};

use super::{Choice, Object, ObjectHint, Role, filter, filter_object};
use LiteralStep::{Element, Key};

fn parent(hash: &SyntaxNode) -> Option<SyntaxNode> {
    query::hash_at(&hash.parent()?)
}

/// Locate the aggregation owning this hash, skipping intervening sort,
/// range or filter hashes. Only buckets consume the 'aggregation' key.
fn scope<'a>(
    mut path: &'a [LiteralStep],
    hash: &SyntaxNode,
    value: bool,
    kind: impl Fn(&SyntaxNode) -> Option<String>,
) -> Option<(SyntaxNode, &'a [LiteralStep])> {
    let mut depth = 0;
    while let [Key(key), rest @ ..] = path
        && key == "aggregation"
    {
        depth += 1;
        path = rest;
    }
    // For a scalar the final key names the value inside the current hash.
    let containers = path.iter().filter(|step| matches!(step, Key(_))).count();
    let mut owner = hash.clone();
    for _ in 0..containers.checked_sub(usize::from(value))? {
        owner = parent(&owner)?;
    }
    let mut ancestor = owner.clone();
    for _ in 0..depth {
        ancestor = parent(&ancestor)?;
        if !TypedObject::Aggregation
            .properties(&kind(&ancestor)?)?
            .accepts("aggregation")
        {
            return None;
        }
    }
    Some((owner, path))
}

pub(super) fn object(path: &[LiteralStep], hash: &SyntaxNode) -> Option<Object> {
    let kind = |hash: &SyntaxNode| Some(literal_properties(hash)?.get("type")?.string()?.0);
    let (owner, path) = scope(path, hash, false, kind)?;
    match path {
        [] => Some(Object::Aggregation),
        [Key(key)]
            if key == "sort"
                && TypedObject::Aggregation
                    .properties(&kind(&owner)?)?
                    .accepts("sort") =>
        {
            Some(Object::Sorting)
        }
        [Key(key), Element, tail @ ..] if key == "filter" && kind(&owner)? == "filter" => {
            filter_object(tail, hash)
        }
        _ => None,
    }
}

pub(super) fn classify(path: &[LiteralStep], position: &LiteralCompletion) -> Option<Role> {
    use Role::*;
    let key = position.key_hash.is_some();
    let hash = position
        .key_hash
        .clone()
        .or_else(|| query::hash_at(&position.expression.node_at(position.range.start())?))?;
    // Completion also runs while a key or the closing delimiter is missing.
    let kind = |hash: &SyntaxNode| query::hash_string_map(hash).remove("type");
    let (owner, path) = scope(path, &hash, !key, kind)?;
    let kind = kind(&owner);
    let kind = kind.as_deref();
    match (path, key) {
        ([], true) => match kind.and_then(|kind| TypedObject::Aggregation.properties(kind)) {
            Some(keys) => Some(Typed(ObjectHint::Properties(
                TypedObject::Aggregation,
                keys,
            ))),
            None => Some(Names(&["name", "type", "field"], "Aggregation")),
        },
        ([Key(name)], false) => match name.as_str() {
            "type" => Some(Typed(ObjectHint::Type(TypedObject::Aggregation))),
            "field" if kind != Some("filter") => Some(Fields),
            "definition" if kind == Some("entity") => Some(EntityDefinition),
            "interval" if kind == Some("histogram") => Some(Names(
                Choice::HistogramInterval.values(),
                "Histogram interval",
            )),
            _ => None,
        },
        ([Key(name), Element], true) if name == "ranges" && kind == Some("range") => {
            Some(Names(&["from", "to", "key"], "Aggregation range"))
        }
        ([Key(name), Element, tail @ ..], _) if name == "filter" && kind == Some("filter") => {
            filter(tail, position)
        }
        ([Key(name), tail @ ..], _)
            if name == "sort" && TypedObject::Aggregation.properties(kind?)?.accepts("sort") =>
        {
            match (tail, key) {
                ([], true) => Some(Names(
                    &["field", "order", "naturalSorting"],
                    "Bucket sorting",
                )),
                ([Key(key)], false) if key == "field" => Some(BucketSort),
                ([Key(key)], false) if key == "order" => {
                    Some(Names(Choice::SortOrder.values(), "Sort direction"))
                }
                _ => None,
            }
        }
        _ => None,
    }
}
