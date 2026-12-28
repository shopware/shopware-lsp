//! The indexed services as Symfony's container builder sees them.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};

use swlsp_extension::ExtensionIndexer;
use swlsp_lsp::{BoxError, Context, DocumentResolver};
use swlsp_parser_php::query as phpquery;
use swlsp_php::{NameResolver, PhpIndex};
use swlsp_php_resolver::MemberResolver;
use swlsp_php_semantic::{Attribute, AttributeValue, AttributeValueKind, Snapshot};
use swlsp_php_types::Kind;
use swlsp_shopware_dal::in_test_directory;
use swlsp_symfony::{Service, ServiceIndex, resolve_tag_name};
use swlsp_textutil::{eq_ignore_case, lowercase};
use swlsp_uriutil::file_uri;

use super::activity::Activity;
use crate::extension_points::contract::vendor;
use crate::extension_points::cursor::is_own;

const AUTOCONFIGURE_PASS: &str =
    "Shopware\\Core\\Framework\\DependencyInjection\\CompilerPass\\AutoconfigureCompilerPass";
const ATTRIBUTES: &str = "Symfony\\Component\\DependencyInjection\\Attribute\\";

/// A configured priority.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Priority {
    pub value: i64,
    /// What the source says, when its value is only known at runtime.
    pub unknown: String,
}

/// Where a service is registered. Symfony keeps the order of registration
/// for equal priorities: the bundles of Shopware come first, plugins after
/// them, and Symfony merges the services of its own bundles in at the end.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Rank(u8, String, u32, u32, String);

impl Rank {
    pub(super) fn of(class: &str, path: &str, start: u32, end: u32, id: &str) -> Rank {
        let origin = match vendor(class) {
            "Shopware" => 0,
            "Symfony" if !is_own(class, path) => 2,
            _ => 1,
        };
        Rank(origin, path.to_owned(), start, end, id.to_owned())
    }

    /// Whether the order of both is known: one file registers them.
    pub(super) fn comparable(&self, other: &Rank) -> bool {
        self.1 == other.1
    }
}

/// `registerForAutoconfiguration(Type::class)->addTag('tag')`.
struct Autoconfigured {
    ty: String,
    tag: String,
    priority: String,
}

pub(super) struct Container {
    pub activity: Activity,
    /// Also those of inactive plugins, which only `disabled` leads to.
    pub services: Vec<Service>,
    /// The services of inactive plugins.
    disabled: BTreeSet<usize>,
    by_id: HashMap<String, usize>,
    by_class: HashMap<String, Vec<usize>>,
    /// By the ID of the decorated service.
    decorators: HashMap<String, Vec<usize>>,
    autoconfigured: Vec<Autoconfigured>,
}

/// A service in the chain of a tag.
pub(super) struct Tagged {
    /// The outermost decorator, or the service itself.
    pub service: usize,
    /// The services it wraps, outermost first.
    pub wraps: Vec<usize>,
    pub priority: Priority,
}

impl Container {
    pub(super) fn read(
        ctx: &Context,
        index: &ServiceIndex,
        extensions: &ExtensionIndexer,
        php: &PhpIndex,
        documents: &dyn DocumentResolver,
    ) -> Result<Container, BoxError> {
        let mut result = Container {
            activity: Activity::read(index, extensions, php),
            services: Vec::new(),
            disabled: BTreeSet::new(),
            by_id: HashMap::new(),
            by_class: HashMap::new(),
            decorators: HashMap::new(),
            autoconfigured: autoconfigured(ctx, php, documents),
        };
        let compiled = index.get_all_service_definitions()?;
        let mut switched_off = BTreeSet::new();
        for mut service in index.service_definitions()?.into_iter().chain(compiled) {
            ctx.check()?;
            // The compiled container adds IDs of its own.
            if service.id.is_empty()
                || service.id.starts_with('.')
                || service.id.ends_with(".inner")
                || other_container(&service.path)
                || result.by_id.contains_key(&lowercase(&service.id))
            {
                continue;
            }
            service.class = service.class.trim_start_matches('\\').to_owned();
            if index.container_exists()
                && service.alias_target.is_empty()
                && matches!(vendor(&service.class), "Shopware" | "Symfony")
                && service.path.replace('\\', "/").contains("/vendor/")
                && index
                    .container_catalog()
                    .get_service_by_id(&service.id)
                    .is_none()
            {
                // An extension or a compiler pass left it out.
                continue;
            }
            if service.class.is_empty() && service.alias_target.is_empty() {
                service.class = if service.id.contains('\\') {
                    service.id.clone()
                } else {
                    index
                        .resolve_service_class_name(&service.parent)?
                        .unwrap_or_default()
                };
            }
            if service.decorates.is_empty() && service.autoconfigure {
                decorator_attribute(php, &mut service);
            }
            let position = result.services.len();
            if result.activity.inactive_plugin(&service.path).is_some() {
                // The second list repeats the services of the first.
                if switched_off.insert((lowercase(&service.id), service.path.clone())) {
                    result.disabled.insert(position);
                    result.services.push(service);
                }
                continue;
            }
            result.by_id.insert(lowercase(&service.id), position);
            if !service.class.is_empty() {
                let class = lowercase(&service.class);
                result.by_class.entry(class).or_default().push(position);
            }
            if !service.decorates.is_empty() {
                let decorated = lowercase(service.decorates.trim_start_matches('\\'));
                let decorators = result.decorators.entry(decorated).or_default();
                decorators.push(position);
            }
            result.services.push(service);
        }
        Ok(result)
    }

    pub(super) fn get(&self, id: &str) -> Option<usize> {
        self.by_id.get(&lowercase(id)).copied()
    }

    /// The service at the bottom of the decorators `id` belongs to.
    pub(super) fn decorated_root(&self, id: &str) -> String {
        let mut root = id.to_owned();
        let mut seen = BTreeSet::new();
        while seen.insert(lowercase(&root))
            && let Some(service) = self.get(&root)
            && !self.services[service].decorates.is_empty()
        {
            root = self.services[service].decorates.clone();
        }
        root
    }

    pub(super) fn of_class(&self, class: &str) -> &[usize] {
        self.by_class
            .get(&lowercase(class))
            .map_or(&[], Vec::as_slice)
    }

    /// The services the container has, without those of inactive plugins.
    pub(super) fn active(&self) -> impl Iterator<Item = (usize, &Service)> {
        self.services
            .iter()
            .enumerate()
            .filter(|(position, _)| !self.disabled.contains(position))
    }

    /// The services of inactive plugins.
    pub(super) fn disabled(&self) -> impl Iterator<Item = usize> {
        self.disabled.iter().copied()
    }

    pub(super) fn disabled_of_class(&self, class: &str) -> Vec<usize> {
        self.disabled()
            .filter(|service| eq_ignore_case(&self.services[*service].class, class))
            .collect()
    }

    pub(super) fn rank(&self, service: usize) -> Rank {
        let service = &self.services[service];
        Rank::of(
            &service.class,
            &service.path,
            service.range.start().into(),
            service.range.end().into(),
            &service.id,
        )
    }

    /// The service `id` with everything around it, in the order of a call:
    /// the outermost decorator first, the service itself last.
    ///
    /// Symfony applies the decorators with a high priority first, so they end
    /// up closest to the service. Among equals the last one registered is the
    /// outermost.
    pub(super) fn stack(&self, id: &str, php: &PhpIndex) -> Vec<usize> {
        self.stack_of(id, php, &mut BTreeSet::new())
    }

    fn stack_of(&self, id: &str, php: &PhpIndex, seen: &mut BTreeSet<String>) -> Vec<usize> {
        let key = lowercase(id);
        if !seen.insert(key.clone()) {
            return Vec::new();
        }
        let Some(position) = self.get(id) else {
            return Vec::new();
        };
        let service = &self.services[position];
        let mut decorators = self.decorators.get(&key).cloned().unwrap_or_default();
        decorators.sort_by_cached_key(|decorator| {
            (
                self.decoration_priority(*decorator, php).value,
                Reverse(self.rank(*decorator)),
            )
        });
        let mut stack = Vec::new();
        for decorator in decorators {
            stack.extend(self.stack_of(&self.services[decorator].id, php, seen));
        }
        if service.alias_target.is_empty() {
            stack.push(position);
        } else {
            stack.extend(self.stack_of(&service.alias_target, php, seen));
        }
        stack
    }

    /// The stack around `id`, as the users of its aliases see it: decorating
    /// an alias wraps the calls made through the alias.
    pub(super) fn widest_stack(&self, id: &str, php: &PhpIndex) -> Vec<usize> {
        let mut widest = self.stack(id, php);
        for (_, alias) in self.active() {
            if !alias.alias_target.is_empty()
                && eq_ignore_case(&alias.alias_target, id)
                && self.decorators.contains_key(&lowercase(&alias.id))
            {
                let stack = self.stack(&alias.id, php);
                if stack.len() > widest.len() {
                    widest = stack;
                }
            }
        }
        widest
    }

    pub(super) fn decoration_priority(&self, service: usize, php: &PhpIndex) -> Priority {
        priority(&self.services[service].decoration_priority, php)
    }

    /// The tags another service receives in the order of their priorities.
    pub(super) fn iterated(&self, php: &PhpIndex, service: usize) -> Vec<(String, String)> {
        let service = &self.services[service];
        let mut result: Vec<(String, String)> = service
            .iterates
            .iter()
            .map(|iterated| (iterated.tag.clone(), iterated.argument.clone()))
            .collect();
        for constructor in php.find_methods(&service.class, "__construct") {
            for parameter in &constructor.parameters {
                for attribute in &parameter.attributes {
                    if is_attribute(attribute, "AutowireIterator")
                        || is_attribute(attribute, "TaggedIterator")
                    {
                        let tag = argument(attribute, "tag", 0)
                            .map(|tag| tag_name(tag, &service.class, php))
                            .unwrap_or_default();
                        if !tag.is_empty() {
                            result.push((tag, parameter.name.to_string()));
                        }
                    }
                }
            }
        }
        result
    }

    /// Whether any service has `tag`, from its configuration or its class.
    pub(super) fn has_tag(&self, tag: &str, php: &PhpIndex) -> bool {
        (0..self.services.len())
            .any(|service| self.tags(service, php).iter().any(|(name, _)| name == tag))
    }

    /// Whether the configuration of any service iterates over `tag`.
    pub(super) fn is_iterated(&self, tag: &str) -> bool {
        self.active()
            .any(|(_, service)| service.iterates.iter().any(|iterated| iterated.tag == tag))
    }

    /// The tags of a service and their configured priorities.
    pub(super) fn tags(&self, service: usize, php: &PhpIndex) -> Vec<(String, String)> {
        let service = &self.services[service];
        let mut result: Vec<(String, String)> = Vec::new();
        let mut add = |tag: &str, priority: &str| {
            if !tag.is_empty() && !result.iter().any(|(name, _)| name == tag) {
                result.push((tag.to_owned(), priority.to_owned()));
            }
        };
        for tag in service.tags.keys() {
            let priority = service.tag_priorities.get(tag);
            add(tag, priority.map_or("", String::as_str));
        }
        // A decorator does not get the tags of its type: it takes over those of
        // the service it decorates.
        let decorator = !service.decorates.is_empty();
        for (tag, ty) in &service.instanceof_tags {
            if !decorator && php.is_subtype_of(&service.class, ty) {
                add(tag, "");
            }
        }
        if !service.autoconfigure {
            return result;
        }
        // Tags of the class itself come before those of its parents.
        let snapshot = php.semantic_snapshot();
        for (owner, attribute) in inherited_attributes(&snapshot, &service.class, !decorator) {
            if !is_attribute(&attribute, "AutoconfigureTag") {
                continue;
            }
            let priority = argument(&attribute, "attributes", 1)
                .into_iter()
                .flat_map(|attributes| &attributes.items)
                .find(|item| item.key.value.as_str() == "priority")
                .map(|item| text_in(&item.value, &owner))
                .unwrap_or_default();
            let tag = argument(&attribute, "name", 0).map(|name| tag_name(name, &owner, php));
            add(&tag.unwrap_or_default(), &priority);
        }
        for rule in &self.autoconfigured {
            if !decorator && php.is_subtype_of(&service.class, &rule.ty) {
                add(&rule.tag, &rule.priority);
            }
        }
        result
    }

    /// The services with `tag` in the order an iterator yields them: high
    /// priorities first, then in the order of registration. A decorator takes
    /// over the tags of the service it decorates.
    pub(super) fn tagged(
        &self,
        ctx: &Context,
        tag: &str,
        php: &PhpIndex,
    ) -> Result<Vec<Tagged>, BoxError> {
        let mut result: Vec<Tagged> = Vec::new();
        for (position, service) in self.active() {
            ctx.check()?;
            if !service.alias_target.is_empty()
                || !(service.autoconfigure
                    || service.tags.contains_key(tag)
                    || service.instanceof_tags.contains_key(tag))
                || !self.tags(position, php).iter().any(|(name, _)| name == tag)
            {
                continue;
            }
            let stack = self.stack(&self.decorated_root(&service.id), php);
            let Some((outermost, wraps)) = stack.split_first() else {
                continue;
            };
            if result.iter().any(|tagged| tagged.service == *outermost) {
                continue;
            }
            // The tag of the outermost decorator wins over those it wraps.
            let configured = stack.iter().find_map(|service| {
                self.tags(*service, php)
                    .into_iter()
                    .find(|(name, _)| name == tag)
                    .map(|(_, priority)| (*service, priority))
            });
            let Some((owner, configured)) = configured else {
                continue;
            };
            result.push(Tagged {
                service: *outermost,
                wraps: wraps.to_vec(),
                priority: self.tag_priority(owner, &configured, php),
            });
        }
        result.sort_by_cached_key(|tagged| {
            (Reverse(tagged.priority.value), self.rank(tagged.service))
        });
        Ok(result)
    }

    /// The services of inactive plugins that would have `tag`.
    pub(super) fn disabled_with_tag(&self, tag: &str, php: &PhpIndex) -> Vec<(usize, Priority)> {
        self.disabled()
            .filter(|service| self.services[*service].alias_target.is_empty())
            .filter_map(|service| {
                let tags = self.tags(service, php);
                let (_, configured) = tags.into_iter().find(|(name, _)| name == tag)?;
                Some((service, self.tag_priority(service, &configured, php)))
            })
            .collect()
    }

    fn tag_priority(&self, service: usize, configured: &str, php: &PhpIndex) -> Priority {
        if configured.is_empty() {
            default_priority(php, &self.services[service])
        } else {
            priority(configured, php)
        }
    }
}

/// Whether Shopware loads the configuration in `path` for its tests or its
/// installer only.
pub(super) fn other_container(path: &str) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    in_test_directory(path)
        || path.replace('\\', "/").contains("/Core/Installer/")
        || name
            .split_once('.')
            .is_some_and(|(stem, _)| stem.ends_with("_test") || stem.ends_with("_e2e"))
}

/// The value of a number or of `Class::CONSTANT`.
pub(super) fn priority(configured: &str, php: &PhpIndex) -> Priority {
    let configured = configured.trim();
    let number: String = configured
        .chars()
        .filter(|character| !matches!(character, ' ' | '\\'))
        .collect();
    let value = if configured.is_empty() {
        Some(0)
    } else if let Some((class, constant)) = configured.split_once("::") {
        php.find_constants(class.trim_start_matches('\\'), constant)
            .first()
            .filter(|constant| constant.ty.kind() == Kind::LiteralInt)
            .and_then(|constant| constant.ty.name().replace('_', "").parse().ok())
    } else {
        match number.as_str() {
            "PHP_INT_MAX" => Some(i64::MAX),
            "-PHP_INT_MAX" | "PHP_INT_MIN" => Some(i64::MIN),
            number => number.replace('_', "").parse().ok(),
        }
    };
    Priority {
        value: value.unwrap_or_default(),
        unknown: if value.is_none() {
            configured.to_owned()
        } else {
            String::new()
        },
    }
}

/// The priority the class of a service gives it when its tag has none.
fn default_priority(php: &PhpIndex, service: &Service) -> Priority {
    if let Some(method) = php
        .find_methods(&service.class, "getDefaultPriority")
        .first()
    {
        return match method.literal_returns() {
            [value] if value.ty.kind() == Kind::LiteralInt => priority(value.ty.name(), php),
            _ => Priority {
                value: 0,
                unknown: format!("{}::getDefaultPriority()", service.class),
            },
        };
    }
    let class = php.find_class(&service.class);
    let attribute = class
        .iter()
        .filter(|_| service.autoconfigure)
        .flat_map(|class| class.attributes())
        .find(|attribute| is_attribute(attribute, "AsTaggedItem"));
    let configured = attribute
        .and_then(|attribute| argument(attribute, "priority", 1))
        .map(text)
        .unwrap_or_default();
    priority(&configured, php)
}

/// Reads `#[AsDecorator]` of the class of an autoconfigured service.
fn decorator_attribute(php: &PhpIndex, service: &mut Service) {
    let Some(class) = php.find_class(&service.class) else {
        return;
    };
    let Some(attribute) = class
        .attributes()
        .iter()
        .find(|attribute| is_attribute(attribute, "AsDecorator"))
    else {
        return;
    };
    service.decorates = argument(attribute, "decorates", 0)
        .map(text)
        .unwrap_or_default();
    service.decoration_priority = argument(attribute, "priority", 1)
        .map(text)
        .unwrap_or_default();
}

fn is_attribute(attribute: &Attribute, name: &str) -> bool {
    attribute
        .name
        .trim_start_matches('\\')
        .strip_prefix(ATTRIBUTES)
        .is_some_and(|short| short == name)
}

fn argument<'a>(
    attribute: &'a Attribute,
    name: &str,
    position: usize,
) -> Option<&'a AttributeValue> {
    attribute
        .arguments
        .iter()
        .find(|argument| argument.name.trim_end_matches(':') == name)
        .or_else(|| {
            attribute
                .arguments
                .get(position)
                .filter(|argument| argument.name.is_empty())
        })
        .map(|argument| &argument.value)
}

/// A string, the name of `Class::class`, or the source of anything else.
fn text(value: &AttributeValue) -> String {
    match value.kind {
        AttributeValueKind::String => value.value.to_string(),
        AttributeValueKind::Null => String::new(),
        AttributeValueKind::ClassConstant => {
            let name = value.value.trim_start_matches('\\');
            name.strip_suffix("::class").unwrap_or(name).to_owned()
        }
        _ => value.expression.to_string(),
    }
}

/// The `text` of a value in an attribute of the class `owner`.
fn text_in(value: &AttributeValue, owner: &str) -> String {
    let text = text(value);
    match text.split_once("::") {
        Some((class, constant)) if matches!(lowercase(class).as_str(), "self" | "static") => {
            format!("{owner}::{constant}")
        }
        _ => text,
    }
}

/// A tag in an attribute of the class `owner`: a string or a constant.
fn tag_name(value: &AttributeValue, owner: &str, php: &PhpIndex) -> String {
    let name = text_in(value, owner);
    resolve_tag_name(&name, Some(php)).unwrap_or(name)
}

/// The attributes of a class, each with the class it stands at. With
/// `parents` also those of everything the class extends or implements.
fn inherited_attributes(
    snapshot: &Snapshot,
    class: &str,
    parents: bool,
) -> Vec<(String, Attribute)> {
    let Some(view) = snapshot.class_views(class).into_iter().next() else {
        return Vec::new();
    };
    MemberResolver::new(snapshot)
        .hierarchy_views(view)
        .into_iter()
        .take(if parents { usize::MAX } else { 1 })
        .flat_map(|owner| {
            let owner = owner.materialize_stored();
            let name = owner.fully_qualified.to_string();
            let attributes = owner.attributes().to_vec();
            attributes
                .into_iter()
                .map(move |attribute| (name.clone(), attribute))
        })
        .collect()
}

/// The tags the installed Shopware adds to autoconfigured services.
fn autoconfigured(
    ctx: &Context,
    php: &PhpIndex,
    documents: &dyn DocumentResolver,
) -> Vec<Autoconfigured> {
    let mut result = Vec::new();
    let Some(pass) = php.find_class(AUTOCONFIGURE_PASS) else {
        return result;
    };
    let Ok(snapshot) = documents.resolve_document(ctx, &file_uri(&pass.path)) else {
        return result;
    };
    let Some(root) = snapshot.document.root() else {
        return result;
    };
    let resolver = NameResolver::new(&root);
    for statement in phpquery::expression_statements(&root) {
        let calls = phpquery::calls(&statement, &[]);
        let Some(ty) = calls
            .iter()
            .find(|call| phpquery::call_method_name(call) == "registerForAutoconfiguration")
            .map(|call| phpquery::argument_value_text(call, 0))
        else {
            continue;
        };
        let Some(ty) = ty.strip_suffix("::class") else {
            continue;
        };
        let ty = resolver.resolve(ty).trim_start_matches('\\').to_owned();
        for call in &calls {
            let tag = phpquery::argument_expression(call, 0);
            let Some(tag) = tag.filter(|_| phpquery::call_method_name(call) == "addTag") else {
                continue;
            };
            let priority = phpquery::argument_expression(call, 1)
                .into_iter()
                .flat_map(|attributes| phpquery::array_items(&attributes))
                .find(|item| {
                    phpquery::array_item_key(item)
                        .is_some_and(|key| phpquery::string_value(&key) == "priority")
                })
                .and_then(|item| phpquery::array_item_value(&item))
                .map(|value| value.text().to_string())
                .unwrap_or_default();
            result.push(Autoconfigured {
                ty: ty.clone(),
                tag: match tag.text().to_string().trim().split_once("::") {
                    Some((class, constant)) => {
                        let class = resolver.resolve(class);
                        let tag = format!("{}::{constant}", class.trim_start_matches('\\'));
                        resolve_tag_name(&tag, Some(php)).unwrap_or(tag)
                    }
                    None => phpquery::string_value(&tag),
                },
                priority,
            });
        }
    }
    result
}
