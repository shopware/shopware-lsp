//! Resolve the entity behind a script repository's criteria and result.
//! Keep EntitySearchResult and its collection as separate objects.
use std::collections::BTreeMap;

use swlsp_parser_twig::{query, syntax::*};
use swlsp_php_resolver::{MemberResolver, ResolvedMember};
use swlsp_php_semantic::{Flags, Snapshot, SymbolKind};
use swlsp_php_types::{Kind, Type};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

/// Mirrors `swlsp_shopware::search_result::ENTITY_SEARCH_RESULT` so `swlsp-twig`
/// stays independent of `swlsp-shopware`.
const RESULT: &str = r"Shopware\Core\Framework\DataAbstractionLayer\Search\EntitySearchResult";
/// Mirrors `swlsp_shopware::search_result::ENTITY_COLLECTION`.
const COLLECTION: &str = r"Shopware\Core\Framework\DataAbstractionLayer\EntityCollection";

/// Mirrors `swlsp_shopware::search_result::CollectionMethod::Read`.
fn is_collection_read_method(name: &str) -> bool {
    matches!(
        name,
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
            | "reduce"
    )
}

use crate::macros::{direct_child, literal_name};
use crate::php_call::accessor_call;
use crate::{PhpAccessResolver, accessor_member_name_node};

mod aggregation;
pub(crate) use aggregation::AggregationCache;
pub use aggregation::{ScriptAggregation, ScriptAggregationLookup, ScriptAggregationOccurrences};

const REPOSITORY: &str = r"Shopware\Core\Framework\DataAbstractionLayer\Facade\RepositoryFacade";
const STORE: &str =
    r"Shopware\Core\Framework\DataAbstractionLayer\Facade\SalesChannelRepositoryFacade";

pub struct ScriptCriteriaUse {
    pub expression: SyntaxNode,
    pub entity: String,
    pub sales_channel: bool,
}

#[derive(Default)]
pub struct ScriptCriteriaUses {
    pub hashes: Vec<ScriptCriteriaUse>,
    pub unknown_aggregations: Vec<ScriptAggregationLookup>,
}

impl PhpAccessResolver<'_> {
    /// A deprecated read can move through `entities` only if the installed
    /// result exposes the collection and the same read exists on it.
    pub fn can_delegate_search_read(
        &self,
        path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
        access: &crate::PhpMemberResolution,
    ) -> bool {
        let [member] = access.members.as_slice() else {
            return false;
        };
        let method = member.symbol.name.as_str();
        if member.symbol.kind != SymbolKind::Method
            || !member.symbol.flags.has(Flags::DEPRECATED)
            || access.receiver.kind() != Kind::Object
            || !self.is_app_script(path)
            || accessor.child_token_of_kind(TK_DOT).is_none()
            || !self
                .snapshot()
                .symbol(member.symbol.container.as_str())
                .is_some_and(|class| class.fully_qualified.trim_start_matches('\\') == RESULT)
        {
            return false;
        }
        if !is_collection_read_method(&method.to_ascii_lowercase()) {
            return false;
        }
        let entities = self.php_members(&access.receiver, "entities");
        let [getter] = entities.members.as_slice() else {
            return false;
        };
        if getter.symbol.kind != SymbolKind::Method
            || getter.symbol.name.as_str() != "getEntities"
            || !getter.symbol.parameters.is_empty()
            || getter.symbol.flags.has(Flags::DEPRECATED)
        {
            return false;
        }
        let collection = self.cached_php_member_type(&access.receiver, "entities");
        if collection.kind() != Kind::Object
            || !self.snapshot().is_subtype_of(collection.name(), COLLECTION)
            || self.snapshot().is_subtype_of(collection.name(), RESULT)
        {
            return false;
        }
        let target = self.php_members(&collection, &access.name);
        matches!(target.members.as_slice(), [read]
        if read.symbol.kind == SymbolKind::Method
            && read.symbol.name.as_str() == method
            && !read.symbol.flags.has(Flags::DEPRECATED)
                && self.can_forward_call(
                    path,
                    root,
                    accessor,
                    (&access.receiver, member),
                    (&collection, read),
                ))
    }

    /// The receiver may be a local alias. Require a repository available
    /// in this hook, and a literal passed to this particular search call.
    pub(crate) fn script_result_type(
        &self,
        path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
        receiver: &Type,
        name: &str,
        declared: &Type,
    ) -> Option<Type> {
        if !matches!(name, "search" | "get" | "result" | "getResult") || !self.is_app_script(path) {
            return None;
        }
        if name != "search" {
            return self.aggregation_member_type(path, root, accessor, receiver, name, declared);
        }
        if declared.name() != RESULT {
            return None;
        }
        self.script_repository(path, accessor, receiver)?;
        let entity = literal_entity(&accessor_call(accessor)?)?;
        self.cached_search_result(&entity)
    }

    fn cached_search_result(&self, entity: &str) -> Option<Type> {
        if let Some(cached) = self.cross.search_results.borrow().get(entity) {
            return cached.clone();
        }
        let result = self.entity_search_result(entity);
        self.cross
            .search_results
            .borrow_mut()
            .insert(entity.to_owned(), result.clone());
        result
    }

    /// Returns `Some(true)` for `SalesChannelRepositoryFacade` (`services.store`),
    /// `Some(false)` for `RepositoryFacade` (`services.repository`).
    fn script_repository(
        &self,
        path: &str,
        accessor: &SyntaxNode,
        receiver: &Type,
    ) -> Option<bool> {
        let (service, sales_channel) = match receiver.name() {
            REPOSITORY => ("repository", false),
            STORE => ("store", true),
            _ => return None,
        };
        self.script_context(path, accessor)
            .is_some_and(|context| {
                context
                    .services
                    .fields()
                    .iter()
                    .any(|field| field.name.as_str() == service && field.ty == *receiver)
            })
            .then_some(sales_channel)
    }

    /// The entity a direct criteria argument or a local criteria hash is
    /// searched on. A local can have several consumers, which must agree.
    pub fn script_criteria_entity(
        &self,
        path: &str,
        root: &SyntaxNode,
        expression: &SyntaxNode,
        cancelled: impl Fn() -> bool,
    ) -> Option<String> {
        if !self.is_app_script(path) {
            return None;
        }
        if expression.parent()?.kind() != TWIG_ASSIGNMENT {
            let call = query::function_call_at(expression)?;
            if query::call_argument(&call, 1, "criteria")? != *expression {
                return None;
            }
            self.script_repository_call(path, root, &call)?;
            return literal_entity(&call);
        }

        self.collect_criteria(path, root, Some(expression), cancelled)
            .hashes
            .pop()
            .map(|entry| entry.entity)
    }

    /// Collect literal criteria and result lookups in one pass over calls.
    pub fn script_criteria_uses(
        &self,
        path: &str,
        root: &SyntaxNode,
        cancelled: impl Fn() -> bool,
    ) -> ScriptCriteriaUses {
        if !self.is_app_script(path) {
            return ScriptCriteriaUses::default();
        }
        self.collect_criteria(path, root, None, cancelled)
    }

    // A cursor request needs only uses of its local assignment. Avoid
    // resolving receivers of unrelated repository calls in that case.
    fn collect_criteria(
        &self,
        path: &str,
        root: &SyntaxNode,
        target: Option<&SyntaxNode>,
        cancelled: impl Fn() -> bool,
    ) -> ScriptCriteriaUses {
        let mut hashes: BTreeMap<_, (SyntaxNode, Option<String>, bool)> = BTreeMap::new();
        let mut unknown_aggregations = Vec::new();
        for call in query::iterate_nodes(root, &[TWIG_FUNCTION_CALL]) {
            if cancelled() {
                return ScriptCriteriaUses::default();
            }
            if target.is_some_and(|hash| call.text_range().start() < hash.text_range().end()) {
                continue;
            }
            let Some(argument) = query::call_argument(&call, 1, "criteria") else {
                if target.is_none()
                    && let Some(lookup) = self.unknown_aggregation(path, root, &call, &cancelled)
                {
                    unknown_aggregations.push(lookup);
                }
                continue;
            };
            let Some(expression) = criteria_hash_expression(&self.sets_for(root), argument) else {
                continue;
            };
            if target.is_some_and(|hash| *hash != expression) {
                continue;
            }
            let Some(is_sales_channel) = self.script_repository_call(path, root, &call) else {
                continue;
            };
            let entity = literal_entity(&call);
            let (_, selected, sales_channel) = hashes
                .entry(expression.text_range().start())
                .or_insert_with(|| (expression, entity.clone(), is_sales_channel));
            *sales_channel &= is_sales_channel;
            if *selected != entity {
                // A dynamic argument or conflicting consumers make this
                // binding ambiguous, even if a later call would agree.
                *selected = None;
            }
        }
        ScriptCriteriaUses {
            hashes: hashes
                .into_values()
                .filter_map(|(expression, entity, sales_channel)| {
                    Some(ScriptCriteriaUse {
                        expression,
                        entity: entity?,
                        sales_channel,
                    })
                })
                .collect(),
            unknown_aggregations,
        }
    }

    fn script_repository_call(
        &self,
        path: &str,
        root: &SyntaxNode,
        call: &SyntaxNode,
    ) -> Option<bool> {
        let operand = direct_child(call, TWIG_OPERAND)?;
        let accessor = direct_child(&operand, TWIG_ACCESSOR)?;
        let method = accessor_member_name_node(&accessor)?;
        if !matches!(
            literal_name(&method).0.as_str(),
            "search" | "ids" | "aggregate" | "searchIds"
        ) {
            return None;
        }
        let receiver = self.accessor_receiver_type(path, root, &accessor);
        self.script_repository(path, &accessor, &receiver)
    }

    fn entity_search_result(&self, name: &str) -> Option<Type> {
        let classes = self.twig?.dal()?.entity_classes(name)?;
        let entity = Type::named(classes.entity.trim_start_matches('\\'), vec![]);
        if entity.is_unknown() || self.snapshot().classes(entity.name()).is_empty() {
            return None;
        }
        // Prefer the concrete collection (and its own methods) when the
        // indexed PHP hierarchy confirms the element type.
        let concrete = Type::named(classes.collection.trim_start_matches('\\'), vec![]);
        let collection = if self.iterable_types(&concrete).1 == entity {
            concrete
        } else {
            Type::named(COLLECTION, vec![entity])
        };
        Some(Type::named(RESULT, vec![collection]))
    }
}

pub(crate) fn criteria_hash_expression(
    sets: &crate::inference::SetIndex,
    expression: SyntaxNode,
) -> Option<SyntaxNode> {
    let (owner, value) = crate::literal_value::assigned_value(sets, expression)?;
    (value.kind() == TWIG_LITERAL_HASH).then_some(owner)
}

pub(crate) fn entity_argument(call: &SyntaxNode) -> Option<SyntaxNode> {
    let argument = query::call_argument(call, 0, "entityName")?;
    let literal = direct_child(&argument, TWIG_LITERAL_STRING)?;
    query::string_is_static(&literal).then_some(literal)
}

fn literal_entity(call: &SyntaxNode) -> Option<String> {
    query::string_value(&entity_argument(call)?)
}

/// A search result is parameterized by the collection it wraps. Only project
/// direct iteration and delegated methods when the installed result still
/// extends EntityCollection.
pub(crate) fn search_collection<'a>(snapshot: &Snapshot, result: &'a Type) -> Option<&'a Type> {
    if result.name() != RESULT {
        return None;
    }
    let [collection] = result.arguments() else {
        return None;
    };
    (collection.kind() == Kind::Object
        && snapshot.is_subtype_of(RESULT, COLLECTION)
        && snapshot.is_subtype_of(collection.name(), COLLECTION))
    .then_some(collection)
}

/// The legacy methods on EntitySearchResult forward to the collection.
/// Preserve the original declaration and deprecation flag for navigation.
pub(crate) fn specialize_result_members(
    snapshot: &Snapshot,
    receiver: &Type,
    members: &mut [ResolvedMember],
) {
    if receiver.name() != RESULT {
        return;
    }
    for member in members {
        let name = member.symbol.name.as_str();
        if member.symbol.kind == SymbolKind::Method
            && matches!(
                name,
                "first" | "firstWhere" | "last" | "get" | "getAt" | "getElements"
            )
            && let Some(collection) = search_collection(snapshot, receiver)
            && let [method] = MemberResolver::new(snapshot)
                .methods(collection, name)
                .as_slice()
            && !method.ty.is_unknown()
        {
            member.ty = method.ty.clone();
        }
    }
}
