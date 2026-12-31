//! Follow a PHP field path to the repository that receives its Criteria.
//! Follow a typed parameter or a single local initialization within the same
//! function, or a fluent chain supplied directly as the criteria argument.
use std::collections::HashMap;
use swlsp_php::DocumentTypeExt as _;

use swlsp_lsp::{Context, TextDocument};
use swlsp_parser_php::{query as php, syntax::*};
use swlsp_php_resolver::NameContext;
use swlsp_shopware_dal::{Definition, PhpFieldReference, follow_associations};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};

use crate::diagnostics::common::{
    local_call_argument, php_type_is_subtype, unwrap_php_parentheses,
};
use crate::php_repository::{Repository, RepositoryResolver};

const CRITERIA_CLASS: &str = r"Shopware\Core\Framework\DataAbstractionLayer\Search\Criteria";

/// Shared prefilter for analysis and refreshes after repository/definition edits.
pub(crate) fn has_criteria_calls(source: &str) -> bool {
    (source.contains("search") || source.contains("aggregate"))
        && (source.contains("addFilter")
            || source.contains("addPostFilter")
            || source.contains("addAssociation") // includes addAssociations
            || source.contains("getAssociation")
            || source.contains("addFields"))
}

pub(crate) fn name_context(root: &SyntaxNode) -> NameContext {
    let mut names = NameContext::new(&php::namespace(root));
    for declaration in php::use_declarations(root) {
        names.add_use_declaration(&declaration.text_string());
    }
    names
}

pub(crate) struct Scopes<'a, 'd> {
    pub names: NameContext,
    resolver: Option<&'a RepositoryResolver>,
    document: &'a TextDocument,
    // One result for every local or inline Criteria, including failures.
    owners: HashMap<(TextRange, Source), Option<Repository<'d>>>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Source {
    Variable(String),
    Creation(TextRange),
}

pub(crate) struct Scope<'d> {
    pub repository: Repository<'d>,
    pub allow_entity_prefix: bool,
    associations: Vec<String>,
}

impl<'d> Scope<'d> {
    pub fn owner(&self, definitions: &'d [Definition]) -> Option<&'d Definition> {
        follow_associations(definitions, self.repository.definition, &self.associations)
    }
}

impl<'a, 'd> Scopes<'a, 'd> {
    pub fn new(
        root: &SyntaxNode,
        document: &'a TextDocument,
        resolver: Option<&'a RepositoryResolver>,
    ) -> Self {
        Self {
            names: name_context(root),
            document,
            resolver,
            owners: HashMap::new(),
        }
    }

    /// Allow suggestions while writing a Criteria before its search is present.
    /// Unrelated builders also have methods named addFields or addAssociation.
    pub fn is_criteria_receiver(&self, literal: &SyntaxNode, completion: bool) -> bool {
        let Some(receiver) = php::call_receiver(literal) else {
            return false;
        };
        if matches!(
            criteria_base(receiver.clone(), &self.names),
            Some((Source::Creation(_), _))
        ) {
            return true;
        }
        if let Some(resolver) = self.resolver
            && let Ok(Some(state)) =
                swlsp_lsp_phpanalysis::for_document(&resolver.php, self.document)
        {
            let ty = &state.document.type_of(&receiver).ty;
            if !ty.is_unknown() {
                return ty.name() == "Criteria"
                    || php_type_is_subtype(ty, Some(&state.snapshot), CRITERIA_CLASS);
            }
        }
        completion && receiver.kind() == PHP_VARIABLE && php::variable_name(&receiver) == "criteria"
    }

    /// Resolve exactly the same terminal field for diagnostics and value
    /// completion. A repository name hint alone cannot prove the owner.
    pub fn check(
        &mut self,
        ctx: &Context,
        literal: &SyntaxNode,
        reference: &PhpFieldReference,
        definitions: &'d [Definition],
        path: swlsp_shopware_dal::FieldPath<'_>,
        deprecated: &mut Vec<super::check::DeprecatedField>,
    ) -> Option<super::check::PathCheck<'d>> {
        use super::check::{check_unscoped, walk_path};
        if let Some(scope) = self
            .resolve(ctx, literal, reference, definitions)
            .filter(|scope| scope.repository.confirmed)
        {
            scope
                .owner(definitions)
                .and_then(|owner| {
                    walk_path(
                        definitions,
                        owner,
                        path,
                        scope.allow_entity_prefix,
                        *reference == PhpFieldReference::Association,
                        deprecated,
                    )
                })
                .filter(|issue| {
                    !scope.repository.sales_channel || !issue.is_sales_channel_field(definitions)
                })
        } else if matches!(reference, PhpFieldReference::Filter(_)) {
            check_unscoped(definitions, path, || ctx.is_cancelled(), deprecated)
        } else {
            None
        }
    }

    pub fn resolve(
        &mut self,
        ctx: &Context,
        literal: &SyntaxNode,
        reference: &PhpFieldReference,
        definitions: &'d [Definition],
    ) -> Option<Scope<'d>> {
        let resolver = self.resolver?;
        let call = literal
            .ancestors()
            .find(|node| node.kind() == PHP_MEMBER_CALL)?;
        if matches!(reference, PhpFieldReference::Filter(_))
            && !matches!(
                php::call_method_name(&call).as_str(),
                "addFilter" | "addPostFilter"
            )
        {
            return None;
        }
        let function = php::function_like_at(literal).or_else(|| literal.ancestors().last())?;
        if !function.text_range().contains_range(call.text_range()) {
            return None;
        }
        let (mut base, associations) = criteria_base(php::call_receiver(&call)?, &self.names)?;
        // The call can be part of the initializer itself. Follow the
        // assignment only when the whole right hand side returns that object.
        if matches!(base, Source::Creation(_))
            && let Some(write) = call
                .ancestors()
                .find(|n| n.kind() == PHP_ASSIGNMENT_EXPRESSION)
            && let Some(target) = write.first_child().filter(|n| n.kind() == PHP_VARIABLE)
            && let Some((initial, hops)) =
                criteria_base(php::assignment_value(&write)?, &self.names)
            && initial == base
            && hops.is_empty()
        {
            base = Source::Variable(php::variable_name(&target));
        }
        let owner = self
            .owners
            .entry((function.text_range(), base.clone()))
            .or_insert_with(|| {
                let receivers = repository_receivers(ctx, &function, &base, &self.names)?;
                let state =
                    swlsp_lsp_phpanalysis::for_document(&resolver.php, self.document).ok()??;
                let mut owner = None;
                for receiver in receivers {
                    let candidate =
                        resolver.resolve(ctx, &state, &receiver, definitions, &self.names)?;
                    if owner
                        .as_ref()
                        .is_some_and(|previous| *previous != candidate)
                    {
                        return None;
                    }
                    owner = Some(candidate);
                }
                owner
            })
            .as_ref()?;
        Some(Scope {
            repository: *owner,
            allow_entity_prefix: matches!(reference, PhpFieldReference::Filter(_))
                && associations.is_empty(),
            associations,
        })
    }
}

fn repository_receivers(
    ctx: &Context,
    scope: &SyntaxNode,
    source: &Source,
    names: &NameContext,
) -> Option<Vec<SyntaxNode>> {
    // A typed parameter already has an incoming value. Like a local,
    // it stops identifying one Criteria as soon as it is reassigned.
    let mut initialized = match source {
        Source::Variable(name) => php::parameters(scope).any(|parameter| {
            php::parameter_name(&parameter).strip_prefix('$') == Some(name.as_str())
                && !php::parameter_variadic(&parameter)
                && is_criteria_class(
                    names,
                    php::parameter_type(&parameter).trim_start_matches('?'),
                )
        }),
        Source::Creation(_) => false,
    };
    let mut receivers = Vec::new();
    for node in scope
        .descendants()
        .filter(|n| matches!(n.kind(), PHP_MEMBER_CALL | PHP_VARIABLE))
    {
        if ctx.is_cancelled() {
            return None;
        }
        if node.kind() == PHP_VARIABLE {
            if let Source::Variable(name) = source
                && php::variable_name(&node) == *name
                && same_scope(scope, &node)
            {
                // A later initialization cannot explain an earlier use.
                if !php::variable_is_write(&node) {
                    if !initialized {
                        return None;
                    }
                    continue;
                }
                let write = node.parent()?;
                if initialized || write.kind() != PHP_ASSIGNMENT_EXPRESSION {
                    return None;
                }
                let (initial, associations) = criteria_base(php::assignment_value(&write)?, names)?;
                if !matches!(initial, Source::Creation(_)) || !associations.is_empty() {
                    return None;
                }
                initialized = true;
            }
            continue;
        }
        if !matches!(
            php::call_method_name(&node).as_str(),
            "search" | "searchIds" | "aggregate"
        ) || !same_scope(scope, &node)
        {
            continue;
        }
        let Some(argument) = local_call_argument(&node, "criteria", 0) else {
            continue;
        };
        if let Some((target, associations)) = criteria_base(argument, names)
            && &target == source
            && associations.is_empty()
        {
            receivers.push(php::call_receiver(&node)?);
        }
    }
    (!receivers.is_empty()).then_some(receivers)
}

fn same_scope(scope: &SyntaxNode, node: &SyntaxNode) -> bool {
    php::function_like_at(node)
        .as_ref()
        .map_or_else(|| scope.parent().is_none(), |function| function == scope)
}

fn is_criteria_class(names: &NameContext, class: &str) -> bool {
    matches!(
        names.resolve_class(class).as_str(),
        CRITERIA_CLASS | "Criteria"
    )
}

fn criteria_base(mut node: SyntaxNode, names: &NameContext) -> Option<(Source, Vec<String>)> {
    let mut associations = Vec::new();
    loop {
        node = unwrap_php_parentheses(&node);
        match node.kind() {
            PHP_VARIABLE => {
                return Some((Source::Variable(php::variable_name(&node)), associations));
            }
            PHP_OBJECT_CREATION => {
                if !is_criteria_class(names, &php::object_class_name(&node)) {
                    return None;
                }
                return Some((Source::Creation(node.text_range()), associations));
            }
            PHP_MEMBER_CALL => {
                match php::call_method_name(&node).as_str() {
                    // Only fluent methods returning $this preserve the receiver.
                    // A method returning another Criteria (e.g. cloneForRead) does not.
                    "addFilter"
                    | "setFilter"
                    | "addPostFilter"
                    | "addAssociation"
                    | "addAssociations"
                    | "addSorting"
                    | "addQuery"
                    | "addAggregation"
                    | "addGroupField"
                    | "addFields"
                    | "excludeFields"
                    | "setLimit"
                    | "setOffset"
                    | "setTitle"
                    | "setIds"
                    | "setTerm"
                    | "setTotalCountMode"
                    | "resetSorting"
                    | "resetAssociations"
                    | "resetQueries"
                    | "resetFilters"
                    | "resetPostFilters"
                    | "resetAggregations"
                    | "resetGroupFields"
                    | "resetFields"
                    | "resetExcludedFields" => {}
                    "getAssociation" => {
                        let path = local_call_argument(&node, "path", 0)?;
                        if path.kind() != PHP_STRING {
                            return None;
                        }
                        let value = php::string_value(&path);
                        if value.contains(['$', '\\']) {
                            return None;
                        }
                        associations.splice(0..0, value.split('.').map(str::to_owned));
                    }
                    _ => return None,
                }
                node = php::call_receiver(&node)?;
            }
            _ => return None,
        }
    }
}

pub(crate) enum FilterKind {
    Equals,
    EqualsAny,
    Other,
}

pub(crate) fn filter_kind(names: &NameContext, class: &str) -> Option<FilterKind> {
    const PREFIX: &str = r"Shopware\Core\Framework\DataAbstractionLayer\Search\Filter\";
    let resolved = names.resolve_class(class);
    match resolved.strip_prefix(PREFIX).unwrap_or(&resolved) {
        "EqualsFilter" | "NotEqualsFilter" => Some(FilterKind::Equals),
        "EqualsAnyFilter" | "NotEqualsAnyFilter" | "EqualsAllFilter" => Some(FilterKind::EqualsAny),
        "ContainsFilter" | "RangeFilter" | "PrefixFilter" | "SuffixFilter" => {
            Some(FilterKind::Other)
        }
        _ => None,
    }
}

pub(crate) fn is_dal_filter(names: &NameContext, class: &str) -> bool {
    filter_kind(names, class).is_some()
}
