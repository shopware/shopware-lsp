//! Trace AggregationResultCollection::get() to this call's criteria.
//! The collection's PHP type alone cannot identify the available names.
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use swlsp_parser_twig::{query, syntax::*};
use swlsp_php_types::Type;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

mod lookup;
mod occurrences;
pub use lookup::ScriptAggregationLookup;
pub use occurrences::ScriptAggregationOccurrences;

use super::literal_entity;
use crate::inference::{MAX_DEPTH, is_nullable, without_null};
use crate::literal_value::{literal_string, value_node};
use crate::macros::{direct_child, literal_name};
use crate::php_call::accessor_call;
use crate::{LoopBinding, PhpAccessResolver, accessor_member_name_node, literal_properties};

const COLLECTION: &str = r"Shopware\Core\Framework\DataAbstractionLayer\Search\AggregationResult\AggregationResultCollection";
const RESULT: &str =
    r"Shopware\Core\Framework\DataAbstractionLayer\Search\AggregationResult\AggregationResult";
const BUCKET: &str =
    r"Shopware\Core\Framework\DataAbstractionLayer\Search\AggregationResult\Bucket\Bucket";

type Results = BTreeMap<String, ScriptAggregation>;
pub(crate) type AggregationCache = Rc<RefCell<HashMap<TextSize, ResultSet>>>;

#[derive(Clone)]
pub(crate) struct ResultSet {
    names: Rc<Results>,
    // Partial lists still provide useful completions, but a missing name
    // is only evidence of a typo when every result is accounted for.
    complete: bool,
}

#[derive(Clone)]
pub struct ScriptAggregation {
    pub declaration: TextRange,
    pub kind: String,
    pub class: &'static str,
    definition: Option<String>,
    nested: Option<Box<ScriptAggregation>>,
}

fn result_class(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "sum" => r"Metric\SumResult",
        "avg" => r"Metric\AvgResult",
        "count" => r"Metric\CountResult",
        "max" => r"Metric\MaxResult",
        "min" => r"Metric\MinResult",
        "stats" => r"Metric\StatsResult",
        "entity" => r"Metric\EntityResult",
        "range" => r"Metric\RangeResult",
        "terms" => r"Bucket\TermsResult",
        "histogram" => r"Bucket\DateHistogramResult",
        _ => return None,
    })
}

fn callee(call: &SyntaxNode) -> Option<SyntaxNode> {
    if call.kind() != TWIG_FUNCTION_CALL {
        return None;
    }
    direct_child(&direct_child(call, TWIG_OPERAND)?, TWIG_ACCESSOR)
}

fn member(accessor: &SyntaxNode) -> Option<String> {
    Some(literal_name(&accessor_member_name_node(accessor)?).0)
}

// Only use unescaped names that work inside either Twig quote.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['\'', '"', '\\'])
        && !name.contains("#{")
        && !name.chars().any(char::is_control)
}

impl PhpAccessResolver<'_> {
    // Follow only local, unambiguous aliases. Each read is resolved at
    // its own offset, including when criteria change after the search.
    fn bound_value(&self, root: &SyntaxNode, expression: &SyntaxNode) -> Option<SyntaxNode> {
        let mut value = value_node(expression)?;
        for _ in 0..MAX_DEPTH {
            if value.kind() != TWIG_LITERAL_NAME {
                return Some(value);
            }
            let Some(binding) = self.unique_assignment(root, &value) else {
                return Some(value);
            };
            value = value_node(&binding)?;
        }
        None
    }

    fn receiver_value(&self, root: &SyntaxNode, accessor: &SyntaxNode) -> Option<SyntaxNode> {
        self.bound_value(root, &direct_child(accessor, TWIG_OPERAND)?)
    }

    fn aggregation_results(
        &self,
        path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
        cancelled: impl Fn() -> bool,
    ) -> Option<ResultSet> {
        let mut source = self.receiver_value(root, accessor)?;
        let projection = as_accessor(&source)?;
        let method = match member(&projection)?.as_str() {
            "aggregations" | "getAggregations" => {
                source = self.receiver_value(root, &projection)?;
                "search"
            }
            "aggregate" => "aggregate",
            _ => return None,
        };
        let repository = callee(&source)?;
        if member(&repository)? != method {
            return None;
        }
        let list = self.repository_aggregation_list(path, root, &source, &repository)?;
        self.results_from_list(root, &list, cancelled)
    }

    // The source call also identifies declarations with no get() yet.
    fn repository_aggregation_list(
        &self,
        path: &str,
        root: &SyntaxNode,
        source: &SyntaxNode,
        repository: &SyntaxNode,
    ) -> Option<SyntaxNode> {
        let receiver = self.accessor_receiver_type(path, root, repository);
        self.script_repository(path, repository, &receiver)?;
        self.cached_search_result(&literal_entity(source)?)?;
        let criteria = self.bound_value(root, &query::call_argument(source, 1, "criteria")?)?;
        let properties = literal_properties(&criteria)?;
        let list = self.bound_value(root, properties.get("aggregations")?.value.as_ref()?)?;
        list.child_token_of_kind(TK_CLOSE_SQUARE)?;
        Some(list)
    }

    fn results_from_list(
        &self,
        root: &SyntaxNode,
        list: &SyntaxNode,
        cancelled: impl Fn() -> bool,
    ) -> Option<ResultSet> {
        let key = list.text_range().start();
        if self.is_prepared(root)
            && let Some(results) = self.aggregations.borrow().get(&key)
        {
            return Some(results.clone());
        }
        let items = direct_child(list, TWIG_LITERAL_ARRAY_INNER)?;
        let mut results = BTreeMap::new();
        let mut seen = BTreeSet::new();
        let mut outer_seen = BTreeSet::new();
        let mut outer_to_inner: BTreeMap<String, String> = BTreeMap::new();
        let mut complete = true;
        for expression in query::list_items(&items) {
            if cancelled() {
                return None;
            }
            let outer_name = self.outer_aggregation_name(root, &expression);
            let Some((name, result)) = self.aggregation(root, &expression) else {
                complete = false;
                if let Some(outer) = outer_name
                    && !outer_seen.insert(outer.clone())
                    && let Some(previous) = outer_to_inner.remove(&outer)
                {
                    results.remove(&previous);
                }
                continue;
            };
            let Some(outer) = outer_name else {
                complete = false;
                continue;
            };
            if !outer_seen.insert(outer.clone()) {
                complete = false;
                if let Some(previous) = outer_to_inner.remove(&outer) {
                    results.remove(&previous);
                }
                results.remove(&name);
                continue;
            }
            if seen.insert(name.clone()) {
                outer_to_inner.insert(outer, name.clone());
                results.insert(name, result);
            } else {
                complete = false;
                results.remove(&name);
            }
        }
        let results = ResultSet {
            names: Rc::new(results),
            complete,
        };
        if self.is_prepared(root) {
            self.aggregations.borrow_mut().insert(key, results.clone());
        }
        Some(results)
    }

    fn outer_aggregation_name(&self, root: &SyntaxNode, expression: &SyntaxNode) -> Option<String> {
        let hash = self.bound_value(root, expression)?;
        let (name, _) = literal_properties(&hash)?.get("name")?.string()?;
        plain_name(&name).then_some(name)
    }

    fn aggregation(
        &self,
        root: &SyntaxNode,
        expression: &SyntaxNode,
    ) -> Option<(String, ScriptAggregation)> {
        let _depth = crate::inference::enter()?;
        let hash = self.bound_value(root, expression)?;
        let properties = literal_properties(&hash)?;
        let (kind, _) = properties.get("type")?.string()?;
        let nested = || self.aggregation(root, properties.get("aggregation")?.value.as_ref()?);
        // EntityAggregator hydrates the wrapped result directly. The
        // collection indexes it by its own name, not the filter's name.
        if kind == "filter" {
            return nested();
        }
        let class = result_class(&kind)?;
        let (name, declaration) = properties.get("name")?.string()?;
        if !plain_name(&name) {
            return None;
        }
        let nested = if matches!(kind.as_str(), "terms" | "histogram") {
            nested().map(|(_, value)| Box::new(value))
        } else {
            None
        };
        let definition = properties
            .get("definition")
            .and_then(|p| p.string())
            .map(|v| v.0);
        Some((
            name,
            ScriptAggregation {
                declaration,
                kind,
                class,
                definition,
                nested,
            },
        ))
    }
}

impl PhpAccessResolver<'_> {
    pub(super) fn aggregation_member_type(
        &self,
        path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
        receiver: &Type,
        name: &str,
        declared: &Type,
    ) -> Option<Type> {
        if without_null(declared).name() != RESULT {
            return None;
        }
        let result = match (without_null(receiver).name(), name) {
            (COLLECTION, "get") => self.selected_result(path, root, accessor)?,
            (BUCKET, "result" | "getResult") => self.bucket_result(path, root, accessor)?,
            _ => return None,
        };
        let class = format!(
            r"Shopware\Core\Framework\DataAbstractionLayer\Search\AggregationResult\{}",
            result.class
        );
        if self.snapshot().classes(&class).len() != 1
            || !self.snapshot().is_subtype_of(&class, RESULT)
        {
            return None;
        }
        // EntityResult's template parameter is the concrete collection,
        // not the individual entity. Preserve the indexed PHP contract.
        let mut args = Vec::new();
        if result.kind == "entity"
            && let Some(entity) = result.definition
            && let Some(search) = self.cached_search_result(&entity)
            && let [collection] = search.arguments()
        {
            args.push(collection.clone());
        }
        let ty = Type::named(&class, args);
        Some(if is_nullable(declared) {
            Type::nullable(ty)
        } else {
            ty
        })
    }

    fn selected_result(
        &self,
        path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
    ) -> Option<ScriptAggregation> {
        let call = accessor_call(accessor)?;
        let argument = query::call_argument(&call, 0, "name")?;
        let (name, _) = literal_string(&value_node(&argument)?)?;
        self.aggregation_results(path, root, accessor, || false)?
            .names
            .get(&name)
            .cloned()
    }

    // A bucket in "for bucket in totals.buckets" belongs to totals.
    // Its result is the nested aggregation, never a sibling in the map.
    fn bucket_result(
        &self,
        path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
    ) -> Option<ScriptAggregation> {
        let _depth = crate::inference::enter()?;
        let bucket = self.receiver_value(root, accessor)?;
        let source = if let Some(binding) = LoopBinding::at(&bucket) {
            if binding.is_key {
                return None;
            }
            let list = self.bound_value(root, &binding.collection)?;
            let access = as_accessor(&list)?;
            if !matches!(member(&access)?.as_str(), "buckets" | "getBuckets") {
                return None;
            }
            self.receiver_value(root, &access)?
        } else {
            let get = callee(&bucket)?;
            if member(&get)? != "get" {
                return None;
            }
            self.receiver_value(root, &get)?
        };
        let owner = as_accessor(&source)?;
        let parent = match member(&owner)?.as_str() {
            "get" => self.selected_result(path, root, &owner)?,
            "result" | "getResult" => self.bucket_result(path, root, &owner)?,
            _ => return None,
        };
        Some(*parent.nested?)
    }
}

fn as_accessor(value: &SyntaxNode) -> Option<SyntaxNode> {
    if value.kind() == TWIG_ACCESSOR {
        Some(value.clone())
    } else {
        callee(value)
    }
}
