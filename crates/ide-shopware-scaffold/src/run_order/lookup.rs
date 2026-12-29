//! Finding the chains a target belongs to.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use swlsp_event::{Index as EventIndex, Occurrence, SourceKind};
use swlsp_extension::{ExtensionIndexer, ShopwareExtension};
use swlsp_ide::analytics::{SourceLineResolver, is_zero, optional_file_uri};
use swlsp_lsp::{BoxError, Context, DocumentResolver};
use swlsp_php::NameResolver;
use swlsp_php_semantic::{Snapshot, Symbol, SymbolKind};
use swlsp_shopware_dal::in_test_directory;
use swlsp_symfony::{ServiceIndex, resolve_tag_name};
use swlsp_textutil::{eq_ignore_case, lowercase};
use swlsp_uriutil::{file_uri, filepath};

use super::activity::reason;
use super::container::{Container, Priority, Rank, priority};
use crate::extension_points::contract::vendor;
use crate::extension_points::cursor::is_own;
use crate::extension_points::lookup::{Lookup, Unknown, split_method};

const EXTENSION_CLASS: &str = "Shopware\\Core\\Framework\\Extensions\\Extension";
const SUBSCRIBER_TAG: &str = "kernel.event_subscriber";
const EXTENSION_PHASES: [&str; 3] = ["pre", "post", "error"];

/// The classes Symfony renames to the name their event is dispatched under:
/// `KernelEvents::ALIASES` and `ConsoleEvents::ALIASES`.
const EVENT_ALIASES: [(&str, &str); 12] = [
    (
        "Symfony\\Component\\Console\\Event\\ConsoleCommandEvent",
        "console.command",
    ),
    (
        "Symfony\\Component\\Console\\Event\\ConsoleErrorEvent",
        "console.error",
    ),
    (
        "Symfony\\Component\\Console\\Event\\ConsoleSignalEvent",
        "console.signal",
    ),
    (
        "Symfony\\Component\\Console\\Event\\ConsoleTerminateEvent",
        "console.terminate",
    ),
    (
        "Symfony\\Component\\HttpKernel\\Event\\ControllerArgumentsEvent",
        "kernel.controller_arguments",
    ),
    (
        "Symfony\\Component\\HttpKernel\\Event\\ControllerEvent",
        "kernel.controller",
    ),
    (
        "Symfony\\Component\\HttpKernel\\Event\\ExceptionEvent",
        "kernel.exception",
    ),
    (
        "Symfony\\Component\\HttpKernel\\Event\\FinishRequestEvent",
        "kernel.finish_request",
    ),
    (
        "Symfony\\Component\\HttpKernel\\Event\\RequestEvent",
        "kernel.request",
    ),
    (
        "Symfony\\Component\\HttpKernel\\Event\\ResponseEvent",
        "kernel.response",
    ),
    (
        "Symfony\\Component\\HttpKernel\\Event\\TerminateEvent",
        "kernel.terminate",
    ),
    (
        "Symfony\\Component\\HttpKernel\\Event\\ViewEvent",
        "kernel.view",
    ),
];

/// Everything that runs around one target.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RunOrder {
    pub target: Target,
    pub chains: Vec<Chain>,
    /// What limits the answer.
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Target {
    /// `event`, `tag` or `service`.
    pub kind: String,
    /// What to call the target in a title.
    pub label: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub class_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub method: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub service: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub route: String,
}

/// Things that run one after the other, or around each other.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Chain {
    /// `decoration`, `tag` or `event`.
    pub kind: String,
    /// The decorated service, the tag or the event.
    pub name: String,
    pub title: String,
    /// The first one runs first. In a decoration it is the outermost.
    pub entries: Vec<Entry>,
    /// What never runs: the user's own listeners, and everything of plugins
    /// that are not active.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inactive: Vec<Entry>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Entry {
    pub class_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub method: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub service: String,
    /// Missing for the service at the end of a decoration.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<i64>,
    /// The configured priority, when its value is only known at runtime. The
    /// position counts it as 0.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub priority_source: String,
    /// The extension or package the class belongs to.
    pub origin: String,
    /// The class belongs to the user.
    #[serde(skip_serializing_if = "is_zero")]
    pub own: bool,
    /// The class is the target of the request.
    #[serde(skip_serializing_if = "is_zero")]
    pub target: bool,
    /// Another entry has the same priority and is registered in another file,
    /// so the order of the two is an assumption.
    #[serde(skip_serializing_if = "is_zero")]
    pub order_uncertain: bool,
    /// The decorated services inside, outermost first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub wraps: Vec<String>,
    /// Why it never runs.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub file_uri: String,
    /// One-based.
    #[serde(skip_serializing_if = "is_zero")]
    pub line: u32,
    /// Where the service or the listener is registered.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub registered_uri: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub registered_line: u32,
}

pub(super) type Revision = ((u64, u64, u64), u64);
/// The container last read and the indexes it was read from.
pub(super) type CachedContainer = Option<(Revision, Arc<Container>)>;

#[derive(Clone)]
pub(super) struct RunOrderLookup {
    pub targets: Lookup,
    pub services: Arc<ServiceIndex>,
    pub events: Option<Arc<EventIndex>>,
    pub extensions: Arc<ExtensionIndexer>,
    pub documents: Arc<dyn DocumentResolver>,
    pub container: Arc<Mutex<CachedContainer>>,
}

/// One request: what it asked for and what it has read so far.
pub(super) struct Request<'a> {
    ctx: &'a Context,
    lookup: &'a RunOrderLookup,
    container: Arc<Container>,
    snapshot: Arc<Snapshot>,
    extensions: Option<Arc<[ShopwareExtension]>>,
    /// The class the target names.
    class: String,
    /// Code lenses only need chain positions, not source locations or origins.
    positions_only: bool,
    lines: SourceLineResolver,
}

/// A listener with everything that decides its position.
struct Listener {
    priority: Priority,
    /// Symfony adds the listeners of `kernel.event_listener` tags first.
    subscriber: bool,
    rank: Rank,
    start: u32,
    entry: Entry,
}

impl RunOrderLookup {
    pub(super) fn revision(&self) -> Revision {
        (
            self.targets.revision(),
            self.events.as_ref().map_or(0, |index| index.revision()),
        )
    }

    fn container(&self, ctx: &Context) -> Result<Arc<Container>, BoxError> {
        let revision = self.revision();
        let cached = |slot: &CachedContainer| {
            slot.as_ref()
                .filter(|(current, _)| *current == revision)
                .map(|(_, container)| container.clone())
        };
        let lock = || {
            self.container
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        if let Some(container) = cached(&lock()) {
            return Ok(container);
        }
        let documents = self.documents.as_ref();
        let container = Container::read(
            ctx,
            &self.services,
            &self.extensions,
            &self.targets.php,
            documents,
        )?;
        let container = Arc::new(container);
        *lock() = Some((revision, container.clone()));
        Ok(container)
    }

    pub(super) fn request<'a>(
        &'a self,
        ctx: &'a Context,
        class: &str,
        positions_only: bool,
    ) -> Result<Request<'a>, BoxError> {
        Ok(Request {
            ctx,
            lookup: self,
            container: self.container(ctx)?,
            snapshot: self.targets.php.semantic_snapshot(),
            extensions: None,
            class: class.to_owned(),
            positions_only,
            lines: SourceLineResolver::default(),
        })
    }

    /// The chains of `target`: an event, a service tag, or anything the
    /// extension points know (a route, a service, a class, `Class::method`).
    pub(super) fn find(&self, ctx: &Context, target: &str) -> Result<RunOrder, BoxError> {
        let target = target.trim().trim_start_matches('\\');
        if target.is_empty() {
            return Err("an event, service tag, route, service or class is required".into());
        }
        let mut request = self.request(ctx, "", false)?;
        let container = request.container.clone();
        // Any string constant could name an event, so tags come first.
        let tag = resolve_tag_name(target, Some(&self.targets.php));
        if let Some(tag) = tag.filter(|tag| tag != target)
            && container.has_tag(&tag, &self.targets.php)
        {
            return request.tag_target(&tag);
        }
        if let Some(found) = request.event_target(target)? {
            return Ok(found);
        }
        let configured = || -> Result<bool, BoxError> {
            let tags = self.services.get_all_tags()?;
            Ok(tags.iter().any(|tag| tag == target))
        };
        if !target.contains('\\')
            && (configured()?
                || container.get(target).is_none() && container.has_tag(target, &self.targets.php))
        {
            return request.tag_target(target);
        }
        match request.service_target(target) {
            Ok(found) => Ok(found),
            Err(error) => match error.downcast::<Unknown>() {
                Ok(unknown) => Err(self.unknown(target, *unknown)),
                Err(error) => Err(error),
            },
        }
    }

    fn unknown(&self, target: &str, mut unknown: Unknown) -> BoxError {
        if unknown.message.starts_with("unknown") {
            let mut names = self.services.get_all_tags().unwrap_or_default();
            if let Some(events) = &self.events
                && let Ok(events) = events.events_view()
            {
                names.extend(events.iter().map(|event| event.name.clone()));
            }
            names.extend(std::mem::take(&mut unknown.similar));
            unknown.similar = swlsp_suggestion::similar(target, &names);
            unknown.message =
                format!("unknown event, service tag, route, service or class {target:?}");
        }
        Box::new(unknown)
    }
}

impl Request<'_> {
    fn event_target(&mut self, target: &str) -> Result<Option<RunOrder>, BoxError> {
        let Some(events) = self.lookup.events.clone() else {
            return Ok(None);
        };
        let php = &self.lookup.targets.php;
        let mut names = Vec::new();
        let mut notes = Vec::new();
        let mut label = target.rsplit('\\').next().unwrap_or_default().to_owned();
        let constant = events.event_name(target);
        let class = php.find_class(target);
        if !constant.is_empty() {
            label = constant.clone();
            names.push(constant);
        } else if let Some(class) = &class
            && php.is_subtype_of(&class.fully_qualified, EXTENSION_CLASS)
        {
            names = extension_names(&events, &class.fully_qualified);
        } else if events.event(target)?.is_some() || alias(target).is_some() {
            names.push(target.to_owned());
        } else {
            return Ok(None);
        }
        if names.is_empty() {
            return Ok(None);
        }
        let mut chains = Vec::new();
        let mut silent = Vec::new();
        for name in names {
            let chain = self.event(&events, &name)?;
            if chain.entries.is_empty() && chain.inactive.is_empty() {
                silent.push(name);
            } else {
                chains.push(chain);
            }
        }
        nothing_listens(&mut notes, &silent);
        Ok(Some(
            self.finish(
                Target {
                    kind: "event".to_owned(),
                    label,
                    class_name: class
                        .map(|class| class.fully_qualified.to_string())
                        .unwrap_or_default(),
                    ..Target::default()
                },
                chains,
                notes,
            ),
        ))
    }

    fn tag_target(&mut self, tag: &str) -> Result<RunOrder, BoxError> {
        let chain = self.tag(tag)?;
        let mut notes = Vec::new();
        if !self.container.is_iterated(tag) {
            notes.push(format!(
                "No service configuration passes the services tagged {tag} on as an iterator. \
                 A compiler pass or a locator may use another order, or none."
            ));
        }
        Ok(self.finish(
            Target {
                kind: "tag".to_owned(),
                label: tag.to_owned(),
                ..Target::default()
            },
            vec![chain],
            notes,
        ))
    }

    fn service_target(&mut self, target: &str) -> Result<RunOrder, BoxError> {
        let php = self.lookup.targets.php.clone();
        let mut found = self.lookup.targets.find(self.ctx, target)?;
        // The extension points do not know the decorators of attributes.
        let root = self.container.decorated_root(&found.target.service);
        if !eq_ignore_case(&root, &found.target.service) {
            let method = match found.target.method.as_str() {
                "" => String::new(),
                method => format!("::{method}"),
            };
            match self
                .lookup
                .targets
                .find(self.ctx, &format!("{root}{method}"))
            {
                Ok(decorated) => found = decorated,
                Err(_) => found.target.service = root,
            }
        }
        // A decorator leads to the service it wraps, but it is what was
        // asked for.
        let (asked, asked_method) = split_method(target);
        self.class = match self.container.get(&asked) {
            Some(service) if php.find_class(&asked).is_none() => {
                self.container.services[service].class.clone()
            }
            _ => asked,
        };
        if self.container.of_class(&self.class).is_empty() && php.find_class(&self.class).is_none()
        {
            self.class = found.target.class_name.clone();
        }
        let method = if asked_method.is_empty() {
            found.target.method.clone()
        } else {
            asked_method
        };
        let mut chains = Vec::new();
        let mut notes = Vec::new();

        let base = &found.target.service;
        let stack = self.container.widest_stack(base, &php);
        let chain = self.decoration(base, &stack, &method);
        if stack.len() > 1 || !chain.inactive.is_empty() {
            chains.push(chain);
        }
        if self.container.of_class(&self.class).is_empty()
            && let Some(service) = self.container.disabled_of_class(&self.class).first()
        {
            let service = &self.container.services[*service];
            let plugin = self.container.activity.inactive_plugin(&service.path);
            notes.extend(
                plugin.map(|plugin| {
                    format!("{} {}", reason(plugin), "Nothing of it runs in the shop.")
                }),
            );
        }
        if let Some(service) = self.container.get(base) {
            for tag in self.iterated_tags(service, &found.target.class_name) {
                chains.push(self.tag(&tag)?);
            }
        }
        if let Some(events) = self.lookup.events.clone() {
            let mut silent = Vec::new();
            let mut seen = BTreeSet::new();
            for way in &found.ways {
                let names = match way.kind.as_str() {
                    "extension" => extension_names(&events, &way.class_name),
                    "event" if way.scaffolds.is_empty() => {
                        notes.push(format!(
                            "{} dispatches {} under a name computed at runtime.",
                            way.published_by, way.class_name
                        ));
                        continue;
                    }
                    "event" if way.event_name.is_empty() => vec![way.class_name.clone()],
                    "event" => {
                        let constant = events.event_name(&way.event_name);
                        vec![if constant.is_empty() {
                            way.event_name.clone()
                        } else {
                            constant
                        }]
                    }
                    _ => continue,
                };
                for name in names {
                    if !seen.insert(lowercase(&name)) {
                        continue;
                    }
                    let chain = self.event(&events, &name)?;
                    if chain.entries.is_empty() && chain.inactive.is_empty() {
                        silent.push(name);
                    } else {
                        chains.push(chain);
                    }
                }
            }
            nothing_listens(&mut notes, &silent);
            self.member_of_tags(&mut chains)?;
            for event in events.events_for_listener(&self.class, &method)? {
                if seen.insert(lowercase(&event.name)) {
                    chains.push(self.event(&events, &event.name)?);
                }
            }
        } else {
            self.member_of_tags(&mut chains)?;
        }
        Ok(self.finish(
            Target {
                kind: "service".to_owned(),
                label: found.target.label(),
                class_name: found.target.class_name,
                method: found.target.method,
                service: found.target.service,
                route: found.target.route,
            },
            chains,
            notes,
        ))
    }

    /// Adds the tagged services the target itself is one of.
    pub(super) fn member_of_tags(&mut self, chains: &mut Vec<Chain>) -> Result<(), BoxError> {
        let container = self.container.clone();
        let php = &self.lookup.targets.php;
        let mut tags = BTreeSet::new();
        for service in container.of_class(&self.class) {
            // Decorators share the tags of the service they wrap.
            let root = container.decorated_root(&container.services[*service].id);
            for service in container.stack(&root, php).into_iter().chain([*service]) {
                let configured = container.tags(service, php);
                tags.extend(configured.into_iter().map(|(tag, _)| tag));
            }
        }
        for service in container.disabled_of_class(&self.class) {
            let configured = container.tags(service, php);
            tags.extend(configured.into_iter().map(|(tag, _)| tag));
        }
        for tag in tags {
            if !container.is_iterated(&tag) {
                continue;
            }
            let chain = self.tag(&tag)?;
            // Hundreds of entity definitions share a tag and nobody cares
            // about their order.
            let ordered = chain.entries.iter().any(|entry| entry.priority != Some(0));
            if ordered || chain.entries.len() <= 25 {
                chains.push(chain);
            }
        }
        Ok(())
    }

    fn finish(&self, target: Target, chains: Vec<Chain>, mut notes: Vec<String>) -> RunOrder {
        let entries = || chains.iter().flat_map(|chain| &chain.entries);
        if entries().any(|entry| entry.order_uncertain) {
            notes.push(
                "Equal priorities run in the order of registration. Across files the order \
                 assumes that the services of Shopware come first, then those of plugins, then \
                 those of Symfony."
                    .to_owned(),
            );
        }
        let activity = &self.container.activity;
        let inactive = chains.iter().any(|chain| !chain.inactive.is_empty());
        if inactive || entries().any(|entry| entry.own || entry.origin != "Shopware") {
            notes.push(if activity.known() {
                "Which plugins are active is read from the compiled container in var/cache. If \
                 that is out of date, clear the cache of the shop."
                    .to_owned()
            } else {
                "Every extension in the project counts, whether it is active or not: no compiled \
                 development container in var/cache tells the state of the plugins."
                    .to_owned()
            });
        }
        let unlisted: BTreeSet<&str> = entries()
            .map(|entry| entry.origin.as_str())
            .filter(|origin| activity.is_unlisted(origin))
            .collect();
        if !unlisted.is_empty() {
            let names: Vec<&str> = unlisted.into_iter().collect();
            notes.push(format!(
                "The compiled container does not know these plugins, so they count as active: {}.",
                names.join(", ")
            ));
        }
        RunOrder {
            target,
            chains,
            notes,
        }
    }

    /// The tags `service` iterates over, in the order its code uses them.
    fn iterated_tags(&self, service: usize, class: &str) -> Vec<String> {
        let php = &self.lookup.targets.php;
        let iterated = self.container.iterated(php, service);
        if iterated.is_empty() {
            return Vec::new();
        }
        let constructor = php.find_methods(class, "__construct").into_iter().next();
        let source = constructor
            .as_ref()
            .and_then(|constructor| self.source_after(constructor))
            .unwrap_or_default();
        let mut tags: Vec<(usize, String)> = iterated
            .into_iter()
            .map(|(tag, argument)| {
                let name = match argument.parse::<usize>() {
                    Ok(position) => constructor
                        .as_ref()
                        .and_then(|constructor| constructor.parameters.get(position))
                        .map(|parameter| parameter.name.to_string())
                        .unwrap_or_default(),
                    Err(_) => argument,
                };
                let used = first_use(&source, name.trim_start_matches('$'));
                (used.unwrap_or(usize::MAX), tag)
            })
            .collect();
        // Stable: unknown uses stay in the order of the arguments.
        tags.sort_by_key(|(used, _)| *used);
        let mut seen = BTreeSet::new();
        tags.retain(|(_, tag)| seen.insert(tag.clone()));
        tags.into_iter().map(|(_, tag)| tag).collect()
    }

    fn source_after(&self, method: &Symbol) -> Option<String> {
        let uri = file_uri(&method.path);
        let snapshot = self
            .lookup
            .documents
            .resolve_document(self.ctx, &uri)
            .ok()?;
        let source = snapshot.document.line_index().source().to_string();
        source
            .get(usize::from(method.range.end())..)
            .map(str::to_owned)
    }

    /// The decorated services the class of the request is part of.
    pub(super) fn decorations_of_class(&mut self) -> Vec<Chain> {
        let container = self.container.clone();
        let php = self.lookup.targets.php.clone();
        let mut roots = BTreeSet::new();
        let mut result = Vec::new();
        for service in container.of_class(&self.class) {
            let root = container.decorated_root(&container.services[*service].id);
            let stack = container.widest_stack(&root, &php);
            if stack.len() > 1 && roots.insert(lowercase(&root)) {
                result.push(self.decoration(&root, &stack, ""));
            }
        }
        for service in container.disabled_of_class(&self.class) {
            let decorates = &container.services[service].decorates;
            let root = container.decorated_root(decorates);
            if !root.is_empty() && roots.insert(lowercase(&root)) {
                let stack = container.widest_stack(&root, &php);
                result.push(self.decoration(&root, &stack, ""));
            }
        }
        result
    }

    fn decoration(&mut self, id: &str, stack: &[usize], method: &str) -> Chain {
        let container = self.container.clone();
        let php = self.lookup.targets.php.clone();
        let last = stack.len().saturating_sub(1);
        let priorities: Vec<Priority> = stack
            .iter()
            .map(|service| container.decoration_priority(*service, &php))
            .collect();
        let entries = stack
            .iter()
            .enumerate()
            .map(|(position, service)| {
                let mut entry = self.service_entry(*service, method);
                if position < last {
                    entry.priority = Some(priorities[position].value);
                    entry.priority_source = priorities[position].unknown.clone();
                }
                let tied = |other: usize| {
                    other < last
                        && position < last
                        && priorities[other].value == priorities[position].value
                        && eq_ignore_case(
                            &container.services[stack[other]].decorates,
                            &container.services[*service].decorates,
                        )
                        && !container
                            .rank(stack[other])
                            .comparable(&container.rank(*service))
                };
                entry.order_uncertain = tied(position + 1) || (position > 0 && tied(position - 1));
                entry
            })
            .collect();
        let inactive = container
            .disabled()
            .filter(|service| {
                let decorates = container.services[*service]
                    .decorates
                    .trim_start_matches('\\');
                !decorates.is_empty()
                    && (eq_ignore_case(decorates, id)
                        || stack.iter().any(|service| {
                            eq_ignore_case(&container.services[*service].id, decorates)
                        }))
            })
            .map(|service| {
                let priority = container.decoration_priority(service, &php);
                self.disabled_entry(service, method, priority)
            })
            .collect();
        let short = id.rsplit('\\').next().unwrap_or(id);
        Chain {
            kind: "decoration".to_owned(),
            name: id.to_owned(),
            title: format!("Decorators of {short}, outermost first"),
            entries,
            inactive,
        }
    }

    fn tag(&mut self, tag: &str) -> Result<Chain, BoxError> {
        let container = self.container.clone();
        let php = self.lookup.targets.php.clone();
        let tagged = container.tagged(self.ctx, tag, &php)?;
        let positions: Vec<(i64, Rank)> = tagged
            .iter()
            .map(|tagged| (tagged.priority.value, container.rank(tagged.service)))
            .collect();
        let entries = tagged
            .iter()
            .enumerate()
            .map(|(position, tagged)| {
                let mut entry = self.service_entry(tagged.service, "");
                entry.priority = Some(tagged.priority.value);
                entry.priority_source = tagged.priority.unknown.clone();
                entry.order_uncertain = uncertain(&positions, position);
                entry.wraps = tagged
                    .wraps
                    .iter()
                    .map(|service| container.services[*service].id.clone())
                    .collect();
                entry.target |= tagged.wraps.iter().any(|service| {
                    eq_ignore_case(&container.services[*service].class, &self.class)
                });
                entry
            })
            .collect();
        let inactive = container
            .disabled_with_tag(tag, &php)
            .into_iter()
            .map(|(service, priority)| self.disabled_entry(service, "", priority))
            .collect();
        Ok(Chain {
            kind: "tag".to_owned(),
            name: tag.to_owned(),
            title: format!("Services tagged {tag}"),
            entries,
            inactive,
        })
    }

    pub(super) fn event(&mut self, events: &EventIndex, name: &str) -> Result<Chain, BoxError> {
        let mut names = vec![name.to_owned()];
        names.extend(alias(name).map(str::to_owned));
        let mut listeners = Vec::new();
        let mut inactive = Vec::new();
        for name in &names {
            let Some(event) = events.event(name)? else {
                continue;
            };
            // The compiled container repeats the listeners of the source.
            let (compiled, source): (Vec<_>, Vec<_>) = event
                .listeners()
                .into_iter()
                .partition(|occurrence| in_compiled_container(&occurrence.file));
            for occurrence in source.into_iter().chain(compiled) {
                self.ctx.check()?;
                if !in_test_directory(&occurrence.file) {
                    self.listener(&occurrence, &mut listeners, &mut inactive);
                }
            }
        }
        // An attribute without effect matters only if no tag does its work.
        inactive.retain(|entry: &Entry| {
            !listeners.iter().any(|listener: &Listener| {
                eq_ignore_case(&listener.entry.class_name, &entry.class_name)
                    && eq_ignore_case(&listener.entry.method, &entry.method)
            })
        });
        listeners.sort_by(|left, right| {
            let key = |listener: &Listener| (Reverse(listener.priority.value), listener.subscriber);
            key(left)
                .cmp(&key(right))
                .then_with(|| left.rank.cmp(&right.rank))
                .then_with(|| left.start.cmp(&right.start))
        });
        let positions: Vec<((i64, bool), Rank)> = listeners
            .iter()
            .map(|listener| {
                (
                    (listener.priority.value, listener.subscriber),
                    listener.rank.clone(),
                )
            })
            .collect();
        let entries = listeners
            .into_iter()
            .enumerate()
            .map(|(position, listener)| Entry {
                order_uncertain: uncertain(&positions, position),
                priority: Some(listener.priority.value),
                priority_source: listener.priority.unknown,
                ..listener.entry
            })
            .collect();
        Ok(Chain {
            kind: "event".to_owned(),
            name: name.to_owned(),
            title: format!("Listeners of {}", name.rsplit('\\').next().unwrap_or(name)),
            entries,
            inactive,
        })
    }

    /// Adds a declared listener once for every service that registers it.
    fn listener(
        &mut self,
        occurrence: &Occurrence,
        listeners: &mut Vec<Listener>,
        inactive: &mut Vec<Entry>,
    ) {
        let container = self.container.clone();
        let php = self.lookup.targets.php.clone();
        let priority = self.listener_priority(occurrence);
        let start = u32::from(occurrence.range.start());
        let subscriber = occurrence.source == SourceKind::Subscriber;
        let own = is_own(&occurrence.class, &occurrence.file);
        let mut services: Vec<usize> = container.of_class(&occurrence.class).to_vec();
        let class_symbol = php.find_class(&occurrence.class);
        let class_path = class_symbol
            .as_ref()
            .map_or("", |class| class.path.as_str());
        // An older compiled container may still register the class.
        if let Some(plugin) = [occurrence.file.as_str(), class_path]
            .into_iter()
            .find_map(|path| container.activity.inactive_plugin(path))
        {
            let disabled = container.disabled_of_class(&occurrence.class);
            let entry = match disabled.first() {
                Some(service) => self.disabled_entry(*service, &occurrence.method, priority),
                None if own => Entry {
                    priority: Some(priority.value),
                    priority_source: priority.unknown,
                    reason: reason(plugin),
                    ..self.entry(&occurrence.class, &occurrence.method)
                },
                None => return,
            };
            let known = inactive.iter().any(|known| {
                eq_ignore_case(&known.class_name, &entry.class_name)
                    && eq_ignore_case(&known.method, &entry.method)
                    && known.priority == entry.priority
            });
            if !known {
                inactive.push(entry);
            }
            return;
        }
        match occurrence.source {
            SourceKind::ServiceTag => {
                let service = container
                    .get(&occurrence.service)
                    .or_else(|| services.first().copied());
                let class = service.map_or(occurrence.class.clone(), |service| {
                    container.services[service].class.clone()
                });
                if class.is_empty() || super::container::other_container(&occurrence.file) {
                    return;
                }
                let id = service.map_or(occurrence.service.as_str(), |service| {
                    container.services[service].id.as_str()
                });
                let known = |listener: &Listener| {
                    eq_ignore_case(&listener.entry.class_name, &class)
                        && eq_ignore_case(&listener.entry.method, &occurrence.method)
                };
                if in_compiled_container(&occurrence.file) && listeners.iter().any(known) {
                    return;
                }
                let mut entry = self.entry(&class, &occurrence.method);
                entry.service = id.to_owned();
                if !self.positions_only {
                    entry.registered_uri = optional_file_uri(&occurrence.file);
                    entry.registered_line = self.lines.line(&occurrence.file, start) as u32;
                }
                listeners.push(Listener {
                    priority,
                    subscriber,
                    rank: Rank::of(&class, &occurrence.file, start, start, id),
                    start,
                    entry,
                });
                return;
            }
            SourceKind::Subscriber => {
                // A subclass inherits the events of its parent, and any class
                // those of a trait.
                let shared = class_symbol
                    .as_ref()
                    .is_some_and(|class| class.kind == SymbolKind::Trait);
                if shared {
                    for (position, service) in container.active() {
                        if !service.class.is_empty()
                            && !eq_ignore_case(&service.class, &occurrence.class)
                            && php
                                .find_methods(&service.class, "getSubscribedEvents")
                                .first()
                                .is_some_and(|method| method.path.as_str() == occurrence.file)
                        {
                            services.push(position);
                        }
                    }
                } else {
                    for subtype in self.snapshot.subtype_names(&occurrence.class) {
                        let inherited = container.of_class(&subtype);
                        if inherited.is_empty() {
                            continue;
                        }
                        if php
                            .find_methods(&subtype, "getSubscribedEvents")
                            .first()
                            .is_some_and(|method| method.path.as_str() == occurrence.file)
                        {
                            services.extend_from_slice(inherited);
                        }
                    }
                }
            }
            _ => {}
        }
        if services.is_empty() {
            if own {
                let mut entry = self.entry(&occurrence.class, &occurrence.method);
                entry.priority = Some(priority.value);
                entry.reason = "No service is registered for the class.".to_owned();
                inactive.push(entry);
            }
            return;
        }
        for service in services {
            let definition = &container.services[service];
            let mut entry = self.service_entry(service, &occurrence.method);
            let tagged = subscriber
                && container
                    .tags(service, &php)
                    .iter()
                    .any(|(tag, _)| tag == SUBSCRIBER_TAG);
            if !definition.autoconfigure && !tagged {
                if !own {
                    continue;
                }
                entry.priority = Some(priority.value);
                entry.reason = if subscriber {
                    format!(
                        "The service {} has neither autoconfigure nor the tag {SUBSCRIBER_TAG}.",
                        definition.id
                    )
                } else {
                    format!(
                        "The service {} has no autoconfigure, so the attribute has no effect.",
                        definition.id
                    )
                };
                inactive.push(entry);
                continue;
            }
            listeners.push(Listener {
                priority: priority.clone(),
                subscriber,
                rank: container.rank(service),
                start,
                entry,
            });
        }
    }

    /// Listeners are indexed with the priority as it is written.
    fn listener_priority(&self, occurrence: &Occurrence) -> Priority {
        let php = &self.lookup.targets.php;
        let Some((class, constant)) = occurrence.priority.split_once("::") else {
            return priority(&occurrence.priority, php);
        };
        let class = match lowercase(class).as_str() {
            "self" | "static" => occurrence.class.clone(),
            _ => {
                let uri = file_uri(&occurrence.file);
                let snapshot = self.lookup.documents.resolve_document(self.ctx, &uri);
                snapshot
                    .ok()
                    .and_then(|snapshot| snapshot.document.root())
                    .map(|root| NameResolver::new(&root).resolve(class))
                    .unwrap_or_else(|| class.to_owned())
            }
        };
        let resolved = priority(&format!("{class}::{constant}"), php);
        if resolved.unknown.is_empty() {
            return resolved;
        }
        Priority {
            unknown: occurrence.priority.clone(),
            ..resolved
        }
    }

    fn service_entry(&mut self, service: usize, method: &str) -> Entry {
        let container = self.container.clone();
        let service = &container.services[service];
        let mut entry = self.entry(&service.class, method);
        entry.service = service.id.clone();
        entry.registered_uri = optional_file_uri(&service.path);
        entry.registered_line = if service.path.is_empty() {
            0
        } else {
            service.line
        };
        entry
    }

    /// The entry of a service whose plugin is not active.
    fn disabled_entry(&mut self, service: usize, method: &str, priority: Priority) -> Entry {
        let container = self.container.clone();
        let plugin = container
            .activity
            .inactive_plugin(&container.services[service].path);
        Entry {
            priority: Some(priority.value),
            priority_source: priority.unknown,
            reason: plugin.map(reason).unwrap_or_default(),
            ..self.service_entry(service, method)
        }
    }

    fn origin(&mut self, class: &str, path: &str) -> String {
        let slashed = path.replace('\\', "/");
        if vendor(class) == "Shopware" {
            return "Shopware".to_owned();
        }
        let extensions = self
            .extensions
            .get_or_insert_with(|| self.lookup.extensions.get_all().unwrap_or_default());
        let extension = extensions
            .iter()
            .filter(|extension| filepath::rel_within(&extension.root_path(), path).is_some())
            .max_by_key(|extension| extension.root_path().len());
        if let Some(extension) = extension {
            return extension.name.clone();
        }
        if let Some((_, package)) = slashed.rsplit_once("/vendor/") {
            return package.split('/').take(2).collect::<Vec<_>>().join("/");
        }
        vendor(class).to_owned()
    }

    fn entry(&mut self, class_name: &str, method: &str) -> Entry {
        let target = !class_name.is_empty() && eq_ignore_case(class_name, &self.class);
        if self.positions_only {
            return Entry {
                class_name: class_name.to_owned(),
                method: method.to_owned(),
                target,
                ..Entry::default()
            };
        }
        let php = &self.lookup.targets.php;
        let class = php.find_class(class_name);
        let path = class
            .as_ref()
            .map_or("", |class| class.path.as_str())
            .to_owned();
        let declaration = (!method.is_empty())
            .then(|| php.find_methods(class_name, method).into_iter().next())
            .flatten()
            .filter(|method| !method.path.is_empty() && !method.path.contains("://"))
            .or(class);
        let mut entry = Entry {
            class_name: class_name.to_owned(),
            method: method.to_owned(),
            origin: self.origin(class_name, &path),
            own: is_own(class_name, &path),
            target,
            ..Entry::default()
        };
        if let Some(declaration) = declaration {
            let start = declaration.selection_range.start().into();
            entry.file_uri = optional_file_uri(&declaration.path);
            entry.line = self.lines.line(&declaration.path, start) as u32;
        }
        entry
    }
}

/// Whether the order of an entry and another one with the same priority is an
/// assumption.
fn uncertain<P: PartialEq>(positions: &[(P, Rank)], position: usize) -> bool {
    let (priority, rank) = &positions[position];
    positions
        .iter()
        .any(|(other, other_rank)| other == priority && !other_rank.comparable(rank))
}

fn extension_names(events: &EventIndex, class: &str) -> Vec<String> {
    let name = events.event_name(&format!("{class}::NAME"));
    if name.is_empty() {
        return Vec::new();
    }
    EXTENSION_PHASES
        .iter()
        .map(|phase| format!("{name}.{phase}"))
        .collect()
}

/// The other name of an event Symfony knows under two names.
fn alias(name: &str) -> Option<&'static str> {
    EVENT_ALIASES.iter().find_map(|(class, event)| {
        if eq_ignore_case(class, name) {
            Some(*event)
        } else if *event == name {
            Some(*class)
        } else {
            None
        }
    })
}

fn nothing_listens(notes: &mut Vec<String>, silent: &[String]) {
    if !silent.is_empty() {
        notes.push(format!("Nothing listens to {}.", silent.join(", ")));
    }
}

fn in_compiled_container(path: &str) -> bool {
    path.replace('\\', "/").contains("/var/cache/")
}

/// The first `$this->name` in `source` that is not part of a longer name.
fn first_use(source: &str, name: &str) -> Option<usize> {
    if name.is_empty() {
        return None;
    }
    let needle = format!("$this->{name}");
    source.match_indices(&needle).find_map(|(offset, _)| {
        let next = source[offset + needle.len()..].chars().next();
        (!next.is_some_and(|next| next.is_alphanumeric() || next == '_')).then_some(offset)
    })
}
