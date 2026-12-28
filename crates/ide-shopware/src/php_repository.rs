//! Resolve a Shopware repository receiver independently of any Criteria API.
//! Only a collection linked to a DAL definition, explicit service wiring or
//! the ID of a container lookup proves the entity. A property name is a
//! completion hint.
mod container;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use swlsp_php::DocumentTypeExt as _;

use swlsp_language::LanguageId;
use swlsp_lsp::{Context, WeakServer};
use swlsp_lsp_phpanalysis::State;
use swlsp_parser_php::{query as php, syntax::*};
use swlsp_php::PhpIndex;
use swlsp_php_resolver::NameContext;
use swlsp_php_types::{Kind, Type};
use swlsp_shopware::entity_name_from_identifier;
use swlsp_shopware_dal::{Definition, unique_entity_definition};
use swlsp_symfony::{ConstructorBindings, ServiceIndex};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use crate::diagnostics::common::{local_call_argument, php_type_is_subtype};

pub(crate) use swlsp_shopware::{ENTITY_REPOSITORY_CLASS, SALES_CHANNEL_REPOSITORY_CLASS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Repository<'d> {
    pub definition: &'d Definition,
    pub confirmed: bool,
    pub sales_channel: bool,
}

pub(crate) struct RepositoryResolver {
    pub php: PhpIndex,
    pub services: Option<Arc<ServiceIndex>>,
    pub server: WeakServer,
    live_revision: AtomicU64,
    observed: AtomicBool,
}

impl RepositoryResolver {
    pub fn new(php: PhpIndex, services: Option<Arc<ServiceIndex>>, server: WeakServer) -> Self {
        Self {
            php,
            services,
            server,
            live_revision: AtomicU64::new(0),
            observed: AtomicBool::new(false),
        }
    }

    pub fn mark_observed(&self) {
        self.observed.store(true, Ordering::Release);
    }

    pub fn bump_live(&self) {
        self.live_revision.fetch_add(1, Ordering::AcqRel);
    }

    pub fn input_revision(&self) -> Option<u64> {
        let base = self
            .php
            .analysis_revision()
            .wrapping_add(self.services.as_ref().map_or(0, |s| s.revision()));
        if self.observed.load(Ordering::Acquire) {
            return Some(base.wrapping_add(self.live_revision.load(Ordering::Acquire)));
        }
        let has_config = self.server.open_documents().iter().any(|doc| {
            matches!(doc.language, Some(LanguageId::Xml | LanguageId::Yaml))
                || (doc.language == Some(LanguageId::Php)
                    && swlsp_symfony::is_php_service_config_candidate(doc.source()))
        });
        (!has_config).then_some(base)
    }
}

fn name_hint(receiver: &SyntaxNode) -> Option<String> {
    let name = match receiver.kind() {
        PHP_VARIABLE => php::variable_name(receiver),
        PHP_MEMBER_ACCESS => php::name_value(&php::direct_child(receiver, PHP_NAME)?),
        _ => return None,
    };
    let entity = entity_name_from_identifier(&name, "Repository");
    (!entity.is_empty()).then_some(entity)
}

fn collection(ty: &Type) -> Option<&str> {
    if ty.kind() == Kind::Object {
        let argument = ty.arguments().first()?;
        return (argument.kind() == Kind::Object && !argument.name().is_empty())
            .then(|| argument.name());
    }
    if !matches!(ty.kind(), Kind::Union | Kind::Intersection) {
        return None;
    }
    let mut classes = ty
        .arguments()
        .iter()
        .filter(|part| part.kind() != Kind::Null)
        .map(collection);
    let first = classes.next()??;
    classes.all(|class| class == Some(first)).then_some(first)
}

impl RepositoryResolver {
    pub fn resolve<'d>(
        &self,
        ctx: &Context,
        state: &State,
        receiver: &SyntaxNode,
        definitions: &'d [Definition],
        names: &NameContext,
    ) -> Option<Repository<'d>> {
        let ty = &state.document.type_of(receiver).ty;
        // The type of a container lookup is usually unknown: Shopware
        // registers the repositories while it compiles the container.
        let fetched = container::repository_id(receiver, definitions, names);
        let sales_channel =
            php_type_is_subtype(ty, Some(&state.snapshot), SALES_CHANNEL_REPOSITORY_CLASS)
                || fetched
                    .as_ref()
                    .is_some_and(|id| id.starts_with("sales_channel."));
        if !sales_channel
            && fetched.is_none()
            && !php_type_is_subtype(ty, Some(&state.snapshot), ENTITY_REPOSITORY_CLASS)
        {
            return None;
        }
        let mut owner = None;
        if let Some(class) = collection(ty) {
            let mut matches = definitions.iter().filter(|d| {
                d.collection_class
                    .trim_start_matches('\\')
                    .eq_ignore_ascii_case(class.trim_start_matches('\\'))
            });
            if let Some(first) = matches.next() {
                // A test fixture can declare the same DAL name with a different
                // collection. Keep the exact definition through the whole query.
                if matches.next().is_some() {
                    return None;
                }
                owner = Some(first);
            }
        }

        if let Some(id) = &fetched {
            let entity = id.strip_prefix("sales_channel.").unwrap_or(id);
            let entity = entity.strip_suffix(".repository")?;
            match owner {
                Some(current) if current.name != entity => return None,
                Some(_) => {}
                None => owner = Some(unique_entity_definition(definitions, entity)?),
            }
        }

        // An explicit binding can supply an erased type. Conflicting
        // registrations or a disagreement with PHPDoc are ambiguous.
        if fetched.is_none()
            && let Some(services) = &self.services
            && let Some((class, position, parameter)) = constructor_parameter(receiver)
        {
            let name = php::parameter_name(&parameter);
            let symbol = php::direct_child(&class, PHP_NAME)?.range_trimmed_trivia();
            let class_name = &state
                .document
                .symbols
                .iter()
                .find(|s| s.is_class_like() && s.selection_range == symbol)?
                .fully_qualified;
            let bindings = self.bindings(ctx, services, class_name)?;
            let configured = bindings
                .iter()
                .flat_map(|binding| binding.services(position, &name));
            let autowire = autowired_service(&parameter, names);
            let doc_owner = owner;
            for id in configured.chain(autowire.as_deref()) {
                let Some(entity) = id
                    .strip_prefix("sales_channel.")
                    .unwrap_or(id)
                    .strip_suffix(".repository")
                else {
                    doc_owner?;
                    continue;
                };
                if let Some(current) = owner {
                    if current.name != entity {
                        return None;
                    }
                } else {
                    owner = Some(unique_entity_definition(definitions, entity)?);
                }
            }
        }
        let confirmed = owner.is_some();
        let definition =
            owner.or_else(|| unique_entity_definition(definitions, &name_hint(receiver)?))?;
        Some(Repository {
            definition,
            confirmed,
            sales_channel,
        })
    }

    fn bindings(
        &self,
        ctx: &Context,
        index: &Arc<ServiceIndex>,
        class: &str,
    ) -> Option<Vec<ConstructorBindings>> {
        let mut records = index.constructor_bindings(class).ok()?;
        let key = class.trim_start_matches('\\').to_ascii_lowercase();
        for doc in self.server.open_documents() {
            if ctx.is_cancelled() {
                return None;
            }
            if !matches!(
                doc.language,
                Some(LanguageId::Php | LanguageId::Xml | LanguageId::Yaml)
            ) {
                continue;
            }
            let Ok(path) = swlsp_uriutil::path(&doc.uri) else {
                continue;
            };
            records.retain(|record| !swlsp_uriutil::filepath::same_path(&record.path, &path));
            let live = doc.memoized_analysis(Arc::as_ptr(index) as usize, 0, || {
                doc.root()
                    .map(|root| ConstructorBindings::in_document(&path, &root, doc.line_index()))
                    .unwrap_or_default()
            });
            if let Some(record) = live.get(&key) {
                records.push(record.clone());
            }
        }
        Some(records)
    }
}

/// Match a promoted property or a single direct constructor assignment
/// (`$this->items = $repository`) to its actual parameter.
fn constructor_parameter(receiver: &SyntaxNode) -> Option<(SyntaxNode, usize, SyntaxNode)> {
    let class = php::class_at(receiver)?;
    let constructor = php::methods(&class)
        .into_iter()
        .find(|m| php::method_name(m).eq_ignore_ascii_case("__construct"))?;
    let (name, promoted) = if receiver.kind() == PHP_VARIABLE
        && php::function_like_at(receiver).as_ref() == Some(&constructor)
    {
        (php::variable_key(receiver), false)
    } else {
        let property = this_property(receiver)?;
        let assignments = php::nodes(&constructor, &[PHP_ASSIGNMENT_EXPRESSION]);
        let mut writes = assignments.iter().filter(|assignment| {
            assignment
                .first_child()
                .and_then(|target| this_property(&target))
                .as_ref()
                == Some(&property)
        });
        if let Some(write) = writes.next() {
            let value = php::assignment_value(write)?;
            if writes.next().is_some() || value.kind() != PHP_VARIABLE {
                return None;
            }
            (php::variable_key(&value), false)
        } else {
            (format!("${property}"), true)
        }
    };
    let (position, parameter) = php::parameters(&constructor).enumerate().find(|(_, p)| {
        php::parameter_name(p) == name && (!promoted || !php::declaration_visibility(p).is_empty())
    })?;
    Some((class, position, parameter))
}

fn this_property(node: &SyntaxNode) -> Option<String> {
    if node.kind() != PHP_MEMBER_ACCESS || php::variable_key(&node.first_child()?) != "$this" {
        return None;
    }
    Some(php::name_value(&php::direct_child(node, PHP_NAME)?))
}

fn autowired_service(parameter: &SyntaxNode, names: &NameContext) -> Option<String> {
    php::attributes(parameter).iter().find_map(|attribute| {
        if names.resolve_class(&php::attribute_name(attribute))
            != r"Symfony\Component\DependencyInjection\Attribute\Autowire"
        {
            return None;
        }
        if let Some(service) = local_call_argument(attribute, "service", 1)
            && service.kind() == PHP_STRING
        {
            return Some(php::string_value(&service));
        }
        let value = local_call_argument(attribute, "value", 0)?;
        if value.kind() != PHP_STRING {
            return None;
        }
        php::string_value(&value)
            .strip_prefix('@')
            .map(str::to_owned)
    })
}
