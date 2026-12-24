//! A result name is local to the criteria that declared it. Compare the
//! declaration ranges, even when several calls share the same criteria.
use std::collections::HashSet;

use swlsp_parser_twig::{query, syntax::*};
use swlsp_syntax::{SyntaxNode, TextRange, TextSize};

use super::{ResultSet, callee, lookup::literal_key, member, plain_name};
use crate::literal_completion::completion_token;
use crate::literal_value::literal_string;
use crate::macros::direct_child;
use crate::{PhpAccessResolver, TwigIndexer, literal_properties};

pub struct ScriptAggregationOccurrences {
    pub declaration: TextRange,
    pub lookups: Vec<TextRange>,
}

struct Target {
    name: String,
    declaration: TextRange,
}

impl Target {
    fn matches(&self, results: &ResultSet) -> bool {
        results
            .names
            .get(&self.name)
            .is_some_and(|result| result.declaration == self.declaration)
    }
}

impl ScriptAggregationOccurrences {
    /// A rename must be safe in every list that uses the declaration.
    /// References can still show individually resolved reads of a partial list.
    pub fn at(
        php: &swlsp_php::PhpIndex,
        twig: &TwigIndexer,
        path: &str,
        root: &SyntaxNode,
        offset: u32,
        new_name: Option<&str>,
        cancelled: impl Fn() -> bool,
    ) -> Option<Self> {
        if !twig.is_app_script(path) || cancelled() {
            return None;
        }
        let cursor = TextSize::from(offset);
        let literal = query::literal_string_at(&completion_token(root, cursor)?.parent()?)?;
        let (name, range) = literal_string(&literal)?;
        if !range.contains_inclusive(cursor)
            || !plain_name(&name)
            || new_name.is_some_and(|next| next == name || !plain_name(next))
        {
            return None;
        }
        let lookup = query::function_call_at(&literal)
            .filter(|call| literal_key(call).is_some_and(|(_, key)| key == range))
            .and_then(|call| callee(&call))
            .filter(|accessor| member(accessor).as_deref() == Some("get"));
        if lookup.is_none() {
            let properties = literal_properties(&query::hash_at(&literal)?)?;
            if properties.get("name")?.string()?.1 != range {
                return None;
            }
        }
        let resolver = PhpAccessResolver::new(Some(php), Some(twig)).for_document(root);
        let declaration = if let Some(accessor) = lookup {
            resolver
                .lookup_results(path, root, &accessor, &cancelled)?
                .names
                .get(&name)?
                .declaration
        } else {
            range
        };
        let target = Target { name, declaration };
        resolver.collect_aggregation_occurrences(path, root, target, new_name, cancelled)
    }
}

impl PhpAccessResolver<'_> {
    fn collect_aggregation_occurrences(
        &self,
        path: &str,
        root: &SyntaxNode,
        target: Target,
        new_name: Option<&str>,
        cancelled: impl Fn() -> bool,
    ) -> Option<ScriptAggregationOccurrences> {
        let mut lookups = Vec::new();
        let mut declared = false;
        let mut lists = HashSet::new();
        for call in query::iterate_nodes(root, &[TWIG_FUNCTION_CALL]) {
            if cancelled() {
                return None;
            }
            let Some(accessor) = callee(&call) else {
                continue;
            };
            match member(&accessor).as_deref() {
                Some("aggregate" | "search") if !declared || new_name.is_some() => {
                    let Some(list) = self.repository_aggregation_list(path, root, &call, &accessor)
                    else {
                        continue;
                    };
                    if !lists.insert(list.text_range().start()) {
                        continue;
                    }
                    let results = self.results_from_list(root, &list, &cancelled)?;
                    if let Some(next) = new_name {
                        self.check_aggregation_rename(
                            root, &list, &results, &target, next, &cancelled,
                        )?;
                    }
                    declared |= target.matches(&results);
                }
                Some("get") => {
                    let Some((key, range)) = literal_key(&call) else {
                        continue;
                    };
                    if key != target.name && Some(key.as_str()) != new_name {
                        continue;
                    }
                    let Some(results) = self.lookup_results(path, root, &accessor, &cancelled)
                    else {
                        continue;
                    };
                    if target.matches(&results) {
                        // Do not capture an existing lookup of the proposed name.
                        if key != target.name {
                            return None;
                        }
                        lookups.push(range);
                    }
                }
                _ => {}
            }
        }
        lookups.sort_unstable_by_key(|range| range.start());
        lookups.dedup();
        declared.then_some(ScriptAggregationOccurrences {
            declaration: target.declaration,
            lookups,
        })
    }

    fn check_aggregation_rename(
        &self,
        root: &SyntaxNode,
        list: &SyntaxNode,
        results: &ResultSet,
        target: &Target,
        next: &str,
        cancelled: impl Fn() -> bool,
    ) -> Option<()> {
        let matches = target.matches(results);
        if matches && (!results.complete || results.names.contains_key(next)) {
            return None;
        }
        if !matches && results.complete {
            return Some(());
        }
        let mut outer_names = HashSet::new();
        let items = direct_child(list, TWIG_LITERAL_ARRAY_INNER)?;
        for entry in query::list_items(&items) {
            if cancelled() {
                return None;
            }
            if !matches {
                // A duplicate could have removed this declaration from the
                // result map of another list that shares the same entry.
                if self
                    .aggregation(root, &entry)
                    .is_some_and(|(_, result)| result.declaration == target.declaration)
                {
                    return None;
                }
                continue;
            }
            // Criteria keys use the outer filter's name, while get() uses
            // the wrapped name. Neither namespace may be overwritten.
            let hash = self.bound_value(root, &entry)?;
            let (key, _) = literal_properties(&hash)?.get("name")?.string()?;
            if key == next || !outer_names.insert(key) {
                return None;
            }
        }
        Some(())
    }
}
