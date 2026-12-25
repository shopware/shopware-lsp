//! Collection methods removed from EntitySearchResult in Shopware 6.8.
//! The PHP migration and Twig's deprecated-member fix share this policy.

pub const ENTITY_SEARCH_RESULT: &str =
    r"Shopware\Core\Framework\DataAbstractionLayer\Search\EntitySearchResult";
pub const ENTITY_COLLECTION: &str =
    r"Shopware\Core\Framework\DataAbstractionLayer\EntityCollection";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionMethod {
    /// The same call on the collection preserves the kind of value returned.
    Read,
    /// The caller may depend on the wrapper's total, criteria or aggregations.
    ReturnsResult,
    /// Mutating the wrapped collection can leave the original result unchanged.
    Mutation,
}

/// Classify the resolved PHP method name, lowercased by the caller.
/// Keep the decision to report a migration separate from rewrite safety.
pub fn collection_method(name: &str) -> Option<CollectionMethod> {
    use CollectionMethod::*;
    Some(match name {
        "count"
        | "first"
        | "firstwhere"
        | "flatmap"
        | "fmap"
        | "get"
        | "getat"
        | "getcustomfieldsvalue"
        | "getcustomfieldsvalues"
        | "getelements"
        | "getids"
        | "getkeys"
        | "has"
        | "isempty"
        | "last"
        | "map"
        | "reduce" => Read,
        "filter"
        | "filterandreducebyproperty"
        | "filterbyproperty"
        | "filterinstance"
        | "getlist"
        | "slice" => ReturnsResult,
        "fill" | "insert" | "merge" | "remove" | "set" | "setcustomfields" | "sort"
        | "sortbyidarray" => Mutation,
        _ => return None,
    })
}
