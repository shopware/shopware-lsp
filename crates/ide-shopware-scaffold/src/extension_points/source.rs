//! What the source of a class publishes: extensions and events.

use std::collections::{BTreeMap, BTreeSet};
use swlsp_php::DocumentTypeExt as _;

use swlsp_lsp_phpanalysis::State;
use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::PHP_STRING;
use swlsp_php::NameResolver;
use swlsp_php_semantic::Snapshot;
use swlsp_php_types::{Kind, Type};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_textutil::{eq_ignore_case, lowercase};

pub(super) const EXTENSION_CLASS: &str = "Shopware\\Core\\Framework\\Extensions\\Extension";
const DISPATCHERS: [&str; 3] = [
    "Psr\\EventDispatcher\\EventDispatcherInterface",
    "Symfony\\Contracts\\EventDispatcher\\EventDispatcherInterface",
    "Symfony\\Component\\EventDispatcher\\EventDispatcherInterface",
];

/// The name listeners of an event register for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum EventName {
    /// The class of the event.
    Class,
    /// A string literal, or `Class::CONSTANT`.
    Fixed(String),
    /// Known at runtime only.
    Computed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Published {
    Extension { class: String },
    Event { class: String, name: EventName },
}

/// Something a method of a class publishes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Publication {
    pub method: String,
    pub offset: u32,
    pub what: Published,
}

/// The publications of a class and which of its methods call each other.
#[derive(Debug, Default)]
pub(super) struct ClassSource {
    pub publications: Vec<Publication>,
    calls: BTreeMap<String, BTreeSet<String>>,
}

impl ClassSource {
    /// Reads `class_name` from its analyzed document.
    pub(super) fn read(root: &SyntaxNode, state: &State, class_name: &str) -> ClassSource {
        let resolver = NameResolver::new(root);
        let mut result = ClassSource::default();
        let Some(class) = phpquery::classes(root).into_iter().find(|class| {
            let name = resolver.resolve(&phpquery::class_name(class));
            eq_ignore_case(name.trim_start_matches('\\'), class_name)
        }) else {
            return result;
        };
        for method in phpquery::methods(&class) {
            let name = phpquery::method_name(&method);
            for object in phpquery::object_creations(&method, &[]) {
                let created = resolver.resolve(&phpquery::object_class_name(&object));
                let created = created.trim_start_matches('\\');
                if created.contains('\\')
                    && !eq_ignore_case(created, EXTENSION_CLASS)
                    && state.snapshot.is_subtype_of(created, EXTENSION_CLASS)
                {
                    result.publications.push(Publication {
                        method: name.clone(),
                        offset: object.range_trimmed_trivia().start().into(),
                        what: Published::Extension {
                            class: created.to_owned(),
                        },
                    });
                }
            }
            let called = result.calls.entry(lowercase(&name)).or_default();
            for call in phpquery::calls(&method, &[]) {
                let Some(receiver) = phpquery::call_receiver(&call) else {
                    continue;
                };
                if receiver.text().to_string().trim() == "$this" {
                    called.insert(lowercase(&phpquery::call_method_name(&call)));
                    continue;
                }
                if let Some(event) = dispatched_event(&call, &receiver, state, &resolver) {
                    result.publications.push(Publication {
                        method: name.clone(),
                        offset: call.range_trimmed_trivia().start().into(),
                        what: event,
                    });
                }
            }
        }
        result
    }

    /// `method` and the methods of the class it calls, directly or not.
    pub(super) fn reachable(&self, method: &str) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        let mut pending = vec![lowercase(method)];
        while let Some(name) = pending.pop() {
            if let Some(called) = self.calls.get(&name) {
                pending.extend(called.iter().filter(|name| !seen.contains(*name)).cloned());
            }
            seen.insert(name);
        }
        seen
    }
}

fn dispatched_event(
    call: &SyntaxNode,
    receiver: &SyntaxNode,
    state: &State,
    resolver: &NameResolver,
) -> Option<Published> {
    if !eq_ignore_case(&phpquery::call_method_name(call), "dispatch")
        || !is_dispatcher(&state.document.type_of(receiver).ty, &state.snapshot)
    {
        return None;
    }
    let event = phpquery::argument_expression(call, 0)?;
    let class = class_of(&state.document.type_of(&event).ty)?;
    let name = match phpquery::argument_expression(call, 1) {
        None => EventName::Class,
        Some(name) => event_name(&name, &class, resolver),
    };
    Some(Published::Event { class, name })
}

fn is_dispatcher(ty: &Type, snapshot: &Snapshot) -> bool {
    class_of(ty).is_some_and(|class| {
        DISPATCHERS
            .iter()
            .any(|dispatcher| snapshot.is_subtype_of(&class, dispatcher))
    })
}

/// The one class a value has, besides `null`.
fn class_of(ty: &Type) -> Option<String> {
    match ty.kind() {
        Kind::Object if !ty.name().is_empty() => {
            Some(ty.name().trim_start_matches('\\').to_owned())
        }
        Kind::Union => {
            let mut classes = ty
                .arguments()
                .iter()
                .filter(|part| part.kind() != Kind::Null);
            let class = class_of(classes.next()?)?;
            classes.next().is_none().then_some(class)
        }
        _ => None,
    }
}

fn event_name(node: &SyntaxNode, class: &str, resolver: &NameResolver) -> EventName {
    if node.kind() == PHP_STRING {
        let value = phpquery::string_value(node);
        return if value.is_empty() {
            EventName::Computed
        } else {
            EventName::Fixed(value)
        };
    }
    let text = node.text().to_string();
    let identifier = |value: &str| {
        !value.is_empty()
            && value
                .chars()
                .all(|character| character.is_alphanumeric() || matches!(character, '_' | '\\'))
    };
    let Some((owner, constant)) = text.trim().split_once("::") else {
        return EventName::Computed;
    };
    if !identifier(owner)
        || !identifier(constant)
        || matches!(lowercase(owner).as_str(), "self" | "static" | "parent")
    {
        return EventName::Computed;
    }
    let owner = resolver.resolve(owner);
    let owner = owner.trim_start_matches('\\');
    if !eq_ignore_case(constant, "class") {
        return EventName::Fixed(format!("{owner}::{constant}"));
    }
    if eq_ignore_case(owner, class) {
        EventName::Class
    } else {
        EventName::Fixed(owner.to_owned())
    }
}
