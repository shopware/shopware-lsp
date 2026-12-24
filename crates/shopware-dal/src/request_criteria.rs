//! The typed objects in Shopware's array form of DAL search criteria.
//! These rules describe the request payload independently of its source language.

#[derive(Clone, Copy)]
pub enum TypedObject {
    Filter,
    Aggregation,
}

/// Additional properties once the discriminator `type` is supplied.
#[derive(Clone, Copy)]
pub struct Properties {
    pub required: &'static [&'static str],
    pub optional: &'static [&'static str],
}

impl Properties {
    fn new(required: &'static [&'static str], optional: &'static [&'static str]) -> Self {
        Self { required, optional }
    }

    pub fn accepts(self, key: &str) -> bool {
        self.required.contains(&key) || self.optional.contains(&key)
    }
}

impl TypedObject {
    pub fn types(self) -> &'static [&'static str] {
        match self {
            Self::Filter => &[
                "equals",
                "equalsAny",
                "equalsAll",
                "contains",
                "prefix",
                "suffix",
                "range",
                "multi",
                "not",
                "and",
                "or",
                "nand",
                "nor",
                "since",
                "until",
            ],
            Self::Aggregation => &[
                "avg",
                "max",
                "min",
                "stats",
                "sum",
                "count",
                "range",
                "entity",
                "filter",
                "histogram",
                "terms",
            ],
        }
    }

    /// QueryStringParser and AggregationParser use different shapes even
    /// for shared type names such as `range`. Unknown types prove nothing
    /// about which properties are missing.
    pub fn properties(self, kind: &str) -> Option<Properties> {
        if !self.types().contains(&kind) {
            return None;
        }
        Some(match self {
            Self::Filter => match kind {
                // Compound filters have defaults for queries and operators.
                "multi" | "not" => Properties::new(&[], &["queries", "operator"]),
                "and" | "or" | "nand" | "nor" => Properties::new(&[], &["queries"]),
                "range" => Properties::new(&["field", "parameters"], &[]),
                "since" | "until" => Properties::new(&["field", "value", "parameters"], &[]),
                _ => Properties::new(&["field", "value"], &[]),
            },
            Self::Aggregation => match kind {
                "entity" => Properties::new(&["name", "field", "definition"], &[]),
                "range" => Properties::new(&["name", "field", "ranges"], &[]),
                "filter" => Properties::new(&["name", "filter", "aggregation"], &[]),
                "histogram" => Properties::new(
                    &["name", "field", "interval"],
                    &["format", "timeZone", "sort", "aggregation"],
                ),
                "terms" => Properties::new(&["name", "field"], &["limit", "sort", "aggregation"]),
                _ => Properties::new(&["name", "field"], &[]),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::TypedObject::{Aggregation, Filter};

    #[test]
    fn properties_depend_on_both_the_container_and_type() {
        let range = Filter.properties("range").unwrap();
        assert_eq!(range.required, ["field", "parameters"]);
        assert!(!range.accepts("ranges"));
        let buckets = Aggregation.properties("range").unwrap();
        assert_eq!(buckets.required, ["name", "field", "ranges"]);
        assert!(!buckets.accepts("parameters"));
        assert!(Filter.properties("terms").is_none());
        assert!(Aggregation.properties("multi").is_none());
        assert!(Filter.properties("RANGE").is_none());
    }

    #[test]
    fn nested_filters_and_aggregations_keep_their_defaults() {
        let multi = Filter.properties("multi").unwrap();
        assert!(multi.required.is_empty());
        assert_eq!(multi.optional, ["queries", "operator"]);
        let wrapped = Aggregation.properties("filter").unwrap();
        assert!(wrapped.required.contains(&"aggregation"));
        assert!(!wrapped.accepts("sort"));
        let terms = Aggregation.properties("terms").unwrap();
        assert!(terms.optional.contains(&"aggregation"));
        assert!(terms.accepts("sort"));
    }
}
