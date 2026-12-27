//! Finding the ways to change what a target does.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use swlsp_ide::analytics::{is_zero, optional_file_uri};
use swlsp_lsp::{BoxError, Context, DocumentResolver, WorkspaceEditHost};
use swlsp_php::PhpIndex;
use swlsp_php_resolver::MemberResolver;
use swlsp_php_semantic::{Flags, Snapshot, Symbol, SymbolKind, Visibility};
use swlsp_shopware_dal::in_test_directory;
use swlsp_symfony::{RouteIndexer, Service, ServiceIndex};
use swlsp_textutil::{eq_ignore_case, lowercase, uppercase_first};
use swlsp_uriutil::file_uri;

use super::contract::{contract_of, vendor};
use super::source::{ClassSource, EXTENSION_CLASS, EventName, Publication, Published};

/// What the lookup answers for one target.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ExtensionPoints {
    pub target: Target,
    /// Best first: extensions, then events, then decoration.
    pub ways: Vec<Way>,
    /// What limits the answer.
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Target {
    pub class_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub method: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub service: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub route: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub file_uri: String,
    /// One-based.
    #[serde(skip_serializing_if = "is_zero")]
    pub line: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Way {
    /// `extension`, `event` or `decorate`.
    pub kind: String,
    /// The extension, the event, or the type a decorator implements.
    pub class_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub file_uri: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub line: u32,
    /// `Class::method` that publishes the extension or the event.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub published_by: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub published_uri: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub published_line: u32,
    /// The name an event is dispatched under, when that is not its class.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub event_name: String,
    /// The public properties of an extension.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<Parameter>,
    /// The type of the result of an extension.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub result_type: String,
    /// The services that decorate the target already.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub decorated_by: Vec<String>,
    #[serde(skip_serializing_if = "is_zero")]
    pub deprecated: bool,
    /// The scaffolds that write the code. None when the way needs a decision
    /// the source does not answer, see the notes.
    pub scaffolds: Vec<ScaffoldOffer>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Parameter {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: String,
}

/// A request of `shopware/scaffold/create`, without its directory.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ScaffoldOffer {
    pub label: String,
    /// When to choose it.
    pub detail: String,
    pub kind: String,
    pub name: String,
    pub options: Map<String, Value>,
}

/// The target does not exist.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub(crate) struct Unknown {
    pub message: String,
    pub similar: Vec<String>,
}

#[derive(Clone)]
pub(crate) struct Lookup {
    pub php: PhpIndex,
    pub services: Option<Arc<ServiceIndex>>,
    pub routes: Option<Arc<RouteIndexer>>,
    pub documents: Arc<dyn WorkspaceEditHost>,
}

/// A service and those that decorate it.
#[derive(Default)]
struct Chain {
    id: String,
    class: String,
    decorators: Vec<(String, String)>,
}

impl Target {
    /// `Class` or `Class::method()`, without the namespace.
    pub(crate) fn label(&self) -> String {
        let class = self.class_name.rsplit('\\').next().unwrap_or_default();
        if self.method.is_empty() {
            class.to_owned()
        } else {
            format!("{class}::{}()", self.method)
        }
    }
}

impl Lookup {
    /// Changes with everything the answers depend on.
    pub(crate) fn revision(&self) -> (u64, u64, u64) {
        (
            self.php.revision(),
            self.services.as_ref().map_or(0, |index| index.revision()),
            self.routes.as_ref().map_or(0, |index| index.revision()),
        )
    }

    /// The ways to change `target`: a class, a service ID, a route name or
    /// the path of a route. A class can name a method: `Class::method`.
    pub(crate) fn find(&self, ctx: &Context, target: &str) -> Result<ExtensionPoints, BoxError> {
        let target = target.trim().trim_start_matches('\\');
        if target.is_empty() {
            return Err("a route name, service ID or class is required".into());
        }
        let snapshot = self.php.semantic_snapshot();
        let mut result = ExtensionPoints::default();
        let (mut subject, mut method) = split_method(target);
        if self.php.find_class(&subject).is_none() && self.service_class(&subject).is_none() {
            let (name, controller) = self.route(target)?.ok_or_else(|| self.unknown(target))?;
            result.target.route = name;
            (subject, method) = split_method(controller.trim_start_matches('\\'));
            if method.is_empty() {
                method = "__invoke".to_owned();
            }
        }
        let chain = self.chain(&snapshot, &subject)?;
        let class = self
            .php
            .find_class(&chain.class)
            .ok_or_else(|| self.unknown(target))?;
        result.target.class_name = class.fully_qualified.to_string();
        result.target.service = chain.id.clone();
        result.target.method = method.clone();
        result.target.file_uri = optional_file_uri(&class.path);

        let mut publications = Vec::new();
        self.read(
            ctx,
            &snapshot,
            &class,
            &method,
            &mut result,
            &mut publications,
        )?;
        // The wrappers the same vendor ships publish on behalf of the
        // service too.
        for (_, decorator) in &chain.decorators {
            if eq_ignore_case(vendor(decorator), vendor(&chain.class))
                && let Some(decorator) = self.php.find_class(decorator)
            {
                let mut ignored = ExtensionPoints::default();
                self.read(
                    ctx,
                    &snapshot,
                    &decorator,
                    &method,
                    &mut ignored,
                    &mut publications,
                )?;
            }
        }
        let mut events = Vec::new();
        for publication in publications {
            ctx.check()?;
            match self.published(&snapshot, publication, &mut result.notes) {
                Some(way) if way.kind == "event" => events.push(way),
                Some(way) => result.ways.push(way),
                None => {}
            }
        }
        result.ways.append(&mut events);
        self.decoration(&snapshot, &class, &chain, &mut result);
        let mut seen = BTreeSet::new();
        result.notes.retain(|note| seen.insert(note.clone()));
        Ok(result)
    }

    fn service_class(&self, id: &str) -> Option<String> {
        let services = self.services.as_deref()?;
        services.resolve_service_class_name(id).ok().flatten()
    }

    /// The name and the controller of a route.
    fn route(&self, target: &str) -> Result<Option<(String, String)>, BoxError> {
        let Some(routes) = self.routes.as_deref() else {
            return Ok(None);
        };
        let found = if target.starts_with('/') {
            routes.find_routes_by_path(target)?
        } else {
            routes.get_route_with_php(target, Some(&self.php))?
        };
        Ok(found
            .into_iter()
            .find(|route| !route.controller.is_empty())
            .map(|route| (route.name, route.controller)))
    }

    fn unknown(&self, target: &str) -> BoxError {
        let mut names: Vec<String> = Vec::new();
        if let Some(routes) = &self.routes
            && let Ok(routes) = routes.get_routes_view_with_php(Some(&self.php))
        {
            names.extend(routes.iter().map(|route| route.name.clone()));
        }
        if let Some(services) = &self.services
            && let Ok(services) = services.get_all_services()
        {
            names.extend(services);
        }
        Box::new(Unknown {
            message: format!("unknown route, service or class {target:?}"),
            similar: swlsp_suggestion::similar(target, &names),
        })
    }

    /// The service behind `subject`, a class or a service ID. A type others
    /// implement stands for the one service that is not a decorator.
    fn chain(&self, snapshot: &Snapshot, subject: &str) -> Result<Chain, BoxError> {
        let class = match self.php.find_class(subject) {
            Some(class) => class.fully_qualified.to_string(),
            None => self.service_class(subject).unwrap_or_default(),
        };
        let mut chain = Chain {
            id: String::new(),
            class: class.clone(),
            decorators: Vec::new(),
        };
        let Some(services) = self.services.as_deref() else {
            return Ok(chain);
        };
        let Some(symbol) = self.php.find_class(&class) else {
            return Ok(chain);
        };
        let candidates = |ty: &str| -> Result<Vec<Service>, BoxError> {
            let mut found = services.get_services_by_type(ty)?;
            found.retain(|service| {
                service.alias_target.is_empty() && !in_test_directory(&service.path)
            });
            Ok(found)
        };
        let class_of = |service: &Service| {
            self.service_class(&service.id)
                .unwrap_or_else(|| service.class.clone())
        };
        let mut service = services
            .get_service_by_id(subject)?
            .filter(|service| service.alias_target.is_empty());
        if service.is_none() {
            let open = symbol.kind == SymbolKind::Interface || symbol.flags.has(Flags::ABSTRACT);
            let mut found: Vec<Service> = candidates(&class)?
                .into_iter()
                .filter(|service| {
                    if open {
                        service.decorates.is_empty()
                    } else {
                        eq_ignore_case(class_of(service).trim_start_matches('\\'), &class)
                    }
                })
                .collect();
            if open && found.len() > 1 {
                return Err(Box::new(Unknown {
                    message: format!("{class} has several services; name one of them"),
                    similar: found.into_iter().map(|service| service.id).collect(),
                }));
            }
            service = (!found.is_empty()).then(|| found.remove(0));
        }
        let Some(mut service) = service else {
            return Ok(chain);
        };
        // A decorator is part of the chain of the service it wraps.
        let mut visited = BTreeSet::new();
        while !service.decorates.is_empty() && visited.insert(service.id.clone()) {
            let Some(inner) = services.get_service_by_id(&service.decorates)? else {
                break;
            };
            service = inner;
        }
        let base = class_of(&service);
        if self.php.find_class(&base).is_some() {
            chain.class = base.trim_start_matches('\\').to_owned();
        }
        chain.id = service.id.clone();
        let contract = contract_of(snapshot, &chain.class).map_or_else(
            || chain.class.clone(),
            |contract| contract.fully_qualified.to_string(),
        );
        chain.decorators = candidates(&contract)?
            .into_iter()
            .filter(|decorator| eq_ignore_case(&decorator.decorates, &service.id))
            .map(|decorator| {
                let class = class_of(&decorator);
                (decorator.id, class)
            })
            .collect();
        Ok(chain)
    }

    /// Adds what `class` and its concrete parents publish, limited to what
    /// `method` reaches when one is named.
    fn read(
        &self,
        ctx: &Context,
        snapshot: &Snapshot,
        class: &Symbol,
        method: &str,
        result: &mut ExtensionPoints,
        publications: &mut Vec<(Symbol, Publication)>,
    ) -> Result<(), BoxError> {
        let Some(view) = snapshot.symbol_view(&class.id) else {
            return Ok(());
        };
        let owners: Vec<Symbol> = MemberResolver::new(snapshot)
            .hierarchy_views(view)
            .into_iter()
            .filter(|owner| {
                owner.kind() != SymbolKind::Interface
                    && eq_ignore_case(
                        vendor(owner.fully_qualified()),
                        vendor(&class.fully_qualified),
                    )
            })
            .map(|owner| owner.materialize_stored())
            .collect();
        for owner in owners {
            ctx.check()?;
            if owner.path.is_empty() || owner.path.contains("://") {
                continue;
            }
            let documents: &dyn DocumentResolver = self.documents.as_ref();
            let Ok(snapshot) = documents.resolve_document(ctx, &file_uri(&owner.path)) else {
                continue;
            };
            let document = &snapshot.document;
            let (Some(root), Some(state)) = (
                document.root(),
                swlsp_lsp_phpanalysis::for_document(&self.php, document)?,
            ) else {
                continue;
            };
            let line = |offset: u32| document.line_index().position(offset).0 + 1;
            if owner.id == class.id {
                result.target.line = line(owner.selection_range.start().into());
            }
            let source = ClassSource::read(&root, &state, &owner.fully_qualified);
            let reachable = (!method.is_empty()).then(|| source.reachable(method));
            for mut publication in source.publications {
                if reachable
                    .as_ref()
                    .is_some_and(|methods| !methods.contains(&lowercase(&publication.method)))
                {
                    continue;
                }
                publication.offset = line(publication.offset);
                publications.push((owner.clone(), publication));
            }
        }
        Ok(())
    }

    fn published(
        &self,
        snapshot: &Snapshot,
        (owner, publication): (Symbol, Publication),
        notes: &mut Vec<String>,
    ) -> Option<Way> {
        let (kind, class_name) = match &publication.what {
            Published::Extension { class } => ("extension", class),
            Published::Event { class, .. } => ("event", class),
        };
        let class = self.php.find_class(class_name)?;
        if class.flags.has(Flags::INTERNAL) {
            return None;
        }
        let mut way = Way {
            kind: kind.to_owned(),
            published_by: format!("{}::{}", owner.fully_qualified, publication.method),
            published_uri: optional_file_uri(&owner.path),
            published_line: publication.offset,
            ..self.declared(&class)
        };
        match publication.what {
            Published::Extension { .. } => self.describe_extension(snapshot, &class, &mut way),
            Published::Event { name, .. } => {
                let mut options = Map::from_iter([(
                    "event".to_owned(),
                    Value::from(class.fully_qualified.as_str()),
                )]);
                match name {
                    EventName::Class => {}
                    EventName::Fixed(name) => {
                        options.insert("eventName".to_owned(), Value::from(name.as_str()));
                        way.event_name = name;
                    }
                    EventName::Computed => {
                        notes.push(format!(
                            "{} is dispatched under a name computed at runtime. Read {} for \
                             the name and register the listener for it.",
                            class.name, way.published_by
                        ));
                        return Some(way);
                    }
                }
                way.scaffolds.push(ScaffoldOffer {
                    label: format!("Listen to {}", class.name),
                    detail: format!("Dispatched in {}::{}()", owner.name, publication.method),
                    kind: "event-listener".to_owned(),
                    name: format!("{}Listener", class.name),
                    options,
                });
            }
        }
        Some(way)
    }

    /// The part of a way that comes from the class it is about.
    fn declared(&self, class: &Symbol) -> Way {
        Way {
            class_name: class.fully_qualified.to_string(),
            file_uri: optional_file_uri(&class.path),
            line: swlsp_ide::analytics::SourceLineResolver::default()
                .line(&class.path, class.selection_range.start().into()) as u32,
            deprecated: class.flags.has(Flags::DEPRECATED),
            ..Way::default()
        }
    }

    fn describe_extension(&self, snapshot: &Snapshot, class: &Symbol, way: &mut Way) {
        let mut properties = snapshot.members_of(&class.id);
        properties.retain(|member| {
            member.kind == SymbolKind::Property
                && member.visibility == Visibility::Public
                && !member.flags.has(Flags::STATIC)
        });
        properties.sort_by_key(|member| member.range.start());
        way.parameters = properties
            .into_iter()
            .map(|member| Parameter {
                name: member.name.trim_start_matches('$').to_owned(),
                ty: member.ty.to_string(),
            })
            .collect();
        way.result_type = class
            .extends_types()
            .iter()
            .find(|parent| eq_ignore_case(parent.name().trim_start_matches('\\'), EXTENSION_CLASS))
            .and_then(|parent| parent.arguments().first())
            .map(ToString::to_string)
            .unwrap_or_default();
        let short = class.name.strip_suffix("Extension").unwrap_or(&class.name);
        let call = way
            .published_by
            .rsplit('\\')
            .next()
            .unwrap_or_default()
            .to_owned();
        let phases = [
            (
                "pre",
                format!("Run before {call}()"),
                "Change the input, or set a result and stop the propagation to replace the call",
            ),
            (
                "post",
                format!("Run after {call}()"),
                "Read or change the result",
            ),
            (
                "error",
                format!("Handle a failure of {call}()"),
                "Set a result to recover, otherwise the exception is thrown again",
            ),
        ];
        for (phase, label, detail) in phases {
            if !self.has_phase(phase) {
                continue;
            }
            way.scaffolds.push(ScaffoldOffer {
                label,
                detail: detail.to_owned(),
                kind: "extension-subscriber".to_owned(),
                name: format!("{short}Subscriber"),
                options: Map::from_iter([
                    (
                        "extension".to_owned(),
                        Value::from(class.fully_qualified.as_str()),
                    ),
                    ("phase".to_owned(), Value::from(phase)),
                ]),
            });
        }
    }

    /// Whether the installed Shopware dispatches `phase`. The error phase is
    /// newer than the others.
    fn has_phase(&self, phase: &str) -> bool {
        phase != "error"
            || !self
                .php
                .find_methods(EXTENSION_CLASS, &format!("on{}", uppercase_first(phase)))
                .is_empty()
            || !self
                .php
                .find_methods(
                    "Shopware\\Core\\Framework\\Extensions\\ExtensionDispatcher",
                    phase,
                )
                .is_empty()
    }

    fn decoration(
        &self,
        snapshot: &Snapshot,
        class: &Symbol,
        chain: &Chain,
        result: &mut ExtensionPoints,
    ) {
        if chain.id.is_empty() {
            result.notes.push(format!(
                "{} is not a registered service, so it cannot be decorated.",
                class.name
            ));
            return;
        }
        let Some(contract) = contract_of(snapshot, &class.fully_qualified) else {
            result.notes.push(format!(
                "{} has no public abstract class or interface a decorator could implement. \
                 Do not extend or replace the class itself.",
                class.name
            ));
            return;
        };
        let way = Way {
            kind: "decorate".to_owned(),
            decorated_by: chain.decorators.iter().map(|(id, _)| id.clone()).collect(),
            scaffolds: vec![ScaffoldOffer {
                label: format!("Decorate {}", class.name),
                detail: format!("Wrap every call made through {}", contract.name),
                kind: "service-decorator".to_owned(),
                name: format!("{}Decorator", class.name),
                options: Map::from_iter([
                    ("service".to_owned(), Value::from(chain.id.as_str())),
                    (
                        "contract".to_owned(),
                        Value::from(contract.fully_qualified.as_str()),
                    ),
                ]),
            }],
            ..self.declared(&contract)
        };
        result.ways.push(way);
    }
}

pub(crate) fn split_method(target: &str) -> (String, String) {
    match target.split_once("::") {
        Some((class, method)) => (class.to_owned(), method.trim_end_matches("()").to_owned()),
        None => (target.to_owned(), String::new()),
    }
}
