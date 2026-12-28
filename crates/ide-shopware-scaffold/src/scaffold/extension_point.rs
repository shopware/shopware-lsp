//! The code behind an extension point: a subscriber of a Shopware extension,
//! a listener of an event, and a decorator of a service.

use serde_json::{Map, Value};
use swlsp_ide_php_support::php_signature::{
    constant_default, literal_default, render_type, resolve_native_type,
};
use swlsp_language::LanguageId;
use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::PHP_CLASS_DECLARATION;
use swlsp_php_rewrite::Editor;
use swlsp_php_semantic::{Flags, Snapshot, Symbol, SymbolKind, Visibility};
use swlsp_php_types::Kind;
use swlsp_syntax::SyntaxNode;
use swlsp_textutil::{eq_ignore_case, uppercase_first};

use super::shopware::option_string;
use super::{Provider, Result, errorf};
use crate::extension_points::contract::{GET_DECORATED, delegated_methods};

const SUBSCRIBER_INTERFACE: &str = "Symfony\\Component\\EventDispatcher\\EventSubscriberInterface";
const LISTENER_ATTRIBUTE: &str = "Symfony\\Component\\EventDispatcher\\Attribute\\AsEventListener";
const DECORATOR_ATTRIBUTE: &str = "Symfony\\Component\\DependencyInjection\\Attribute\\AsDecorator";
/// The attribute for the wrapped service, and its name before Symfony 6.3.
const INNER_ATTRIBUTE: &str =
    "Symfony\\Component\\DependencyInjection\\Attribute\\AutowireDecorated";
const OLD_INNER_ATTRIBUTE: &str =
    "Symfony\\Component\\DependencyInjection\\Attribute\\MapDecorated";

impl Provider {
    pub(super) fn extension_subscriber(
        &self,
        namespace: &str,
        class: &str,
        options: &Map<String, Value>,
    ) -> Result<String> {
        let extension = class_option(options, "extension")?;
        let phase = option_string(options, "phase", "pre");
        let (comment, method) = match phase.as_str() {
            "pre" => (
                "Change the input here. To replace the call, set $extension->result and call $extension->stopPropagation().",
                "before",
            ),
            "post" => ("Read or change $extension->result here.", "after"),
            "error" => (
                "$extension->exception holds the failure. Set $extension->result to recover from it.",
                "onError",
            ),
            _ => return Err(errorf!("phase must be pre, post or error, not {phase:?}")),
        };
        let helper = format!("on{}", uppercase_first(&phase));
        // Before the helpers existed the names were put together by hand.
        let helper_exists = self.php.as_ref().is_none_or(|php| {
            php.find_class(&extension).is_none()
                || !php.find_methods(&extension, &helper).is_empty()
        });
        class_source(namespace, class, |editor, declaration| {
            let extension = editor.class_reference(&extension)?;
            let interface = editor.class_reference(SUBSCRIBER_INTERFACE)?;
            editor.add_implements(declaration, &interface)?;
            let event = if helper_exists {
                format!("{extension}::{helper}()")
            } else {
                format!("{extension}::NAME . '.{phase}'")
            };
            Ok(format!(
                "public static function getSubscribedEvents(): array\n{{\n    return [\n        \
                 {event} => '{method}',\n    ];\n}}\n\n\
                 public function {method}({extension} $extension): void\n{{\n    // {comment}\n}}"
            ))
        })
    }

    pub(super) fn event_listener(
        &self,
        namespace: &str,
        class: &str,
        options: &Map<String, Value>,
    ) -> Result<String> {
        let event = class_option(options, "event")
            .map_err(|_| errorf!("event-listener scaffold requires an event class"))?;
        let name = option_string(options, "eventName", "");
        if !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':' | '\\'))
        {
            return Err(errorf!("invalid event name {name:?}"));
        }
        class_source(namespace, class, |editor, declaration| {
            let event = editor.class_reference(&event)?;
            let attribute = editor.class_reference(LISTENER_ATTRIBUTE)?;
            let arguments = if name.is_empty() {
                String::new()
            } else if let Some((owner, constant)) = name.split_once("::") {
                format!("(event: {}::{constant})", editor.class_reference(owner)?)
            } else {
                format!("(event: '{}')", name.replace('\\', "\\\\"))
            };
            editor.add_attribute(declaration, &format!("#[{attribute}{arguments}]"))?;
            Ok(format!(
                "public function __invoke({event} $event): void\n{{\n}}"
            ))
        })
    }

    pub(super) fn service_decorator(
        &self,
        namespace: &str,
        class: &str,
        options: &Map<String, Value>,
    ) -> Result<String> {
        let contract = class_option(options, "contract")?;
        let service = option_string(options, "service", "");
        if service.is_empty() || service.contains(['\'', '\n', ' ']) {
            return Err(errorf!("service-decorator scaffold requires a service ID"));
        }
        let php = self
            .php
            .as_ref()
            .ok_or_else(|| errorf!("the PHP index is unavailable"))?;
        let snapshot = php.semantic_snapshot();
        let symbol = php
            .find_class(&contract)
            .ok_or_else(|| errorf!("class {contract} was not found"))?;
        let methods = delegated_methods(&snapshot, &contract)
            .ok_or_else(|| errorf!("{contract} cannot be implemented by a decorator"))?;
        let inner = if php.find_class(INNER_ATTRIBUTE).is_none()
            && php.find_class(OLD_INNER_ATTRIBUTE).is_some()
        {
            OLD_INNER_ATTRIBUTE
        } else {
            INNER_ATTRIBUTE
        };
        class_source(namespace, class, |editor, declaration| {
            let attribute = editor.class_reference(DECORATOR_ATTRIBUTE)?;
            let decorated = if php.find_class(&service).is_some() {
                format!("{}::class", editor.class_reference(&service)?)
            } else {
                format!("'{service}'")
            };
            editor.add_attribute(
                declaration,
                &format!("#[{attribute}(decorates: {decorated})]"),
            )?;
            let contract = editor.class_reference(&contract)?;
            if symbol.kind == SymbolKind::Interface {
                editor.add_implements(declaration, &contract)?;
            } else {
                editor.set_extends(declaration, &contract)?;
            }
            let inner = editor.class_reference(inner)?;
            let mut members = vec![format!(
                "public function __construct(\n    #[{inner}]\n    \
                 private readonly {contract} $decorated,\n) {{\n}}"
            )];
            let mut sources = std::collections::HashMap::new();
            for method in &methods {
                members.push(delegate(editor, &snapshot, method, &mut sources)?);
            }
            Ok(members.join("\n\n"))
        })
    }
}

/// The class name in option `name`.
fn class_option(options: &Map<String, Value>, name: &str) -> Result<String> {
    let class = option_string(options, name, "")
        .trim_matches(|c| c == '\\' || c == ' ')
        .to_owned();
    let valid = class.contains('\\')
        && class
            .split('\\')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_alphanumeric() || c == '_'));
    if valid {
        Ok(class)
    } else {
        Err(errorf!(
            "option {name} requires a class name with its namespace"
        ))
    }
}

/// A file with one class. `members` edits its head and answers with its
/// members.
fn class_source(
    namespace: &str,
    class: &str,
    members: impl FnOnce(&mut Editor<'_>, &SyntaxNode) -> Result<String>,
) -> Result<String> {
    let skeleton = format!(
        "<?php declare(strict_types=1);\n\nnamespace {namespace};\n\nclass {class} {{\n}}\n"
    );
    let tree = LanguageId::Php
        .parse(&skeleton)
        .ok_or_else(|| errorf!("the PHP parser is unavailable"))?;
    let root = tree.root();
    let declaration = phpquery::classes(&root)
        .into_iter()
        .find(|node| node.kind() == PHP_CLASS_DECLARATION)
        .ok_or_else(|| errorf!("invalid class name {class:?}"))?;
    let mut editor = Editor::new(&skeleton, Some(&root));
    let members = members(&mut editor, &declaration)?;
    editor.insert_class_member(&declaration, &members)?;
    let source = swlsp_rewrite::apply(&skeleton, &editor.finish()?)?;
    // The editor adds to the line of the class; its brace has its own.
    let head = format!("\nclass {class} ");
    let source = match source.split_once(&head) {
        Some((before, rest)) => format!("{before}{head}{}", rest.replacen("{", "\n{", 1)),
        None => source,
    };
    Ok(sorted_imports(&source.replacen(" \n{", "\n{", 1)))
}

/// Orders the block of `use` lines by name.
pub(super) fn sorted_imports(source: &str) -> String {
    let lines: Vec<&str> = source.split('\n').collect();
    let is_import = |line: &&str| line.starts_with("use ");
    let Some(start) = lines.iter().position(is_import) else {
        return source.to_owned();
    };
    let count = lines[start..]
        .iter()
        .take_while(|line| is_import(line))
        .count();
    let mut imports = lines[start..start + count].to_vec();
    imports.sort_by_key(|line| line.trim_end_matches(';').to_owned());
    [&lines[..start], &imports, &lines[start + count..]]
        .concat()
        .join("\n")
}

/// `method` handing its call on to `$this->decorated`.
fn delegate(
    editor: &mut Editor<'_>,
    snapshot: &Snapshot,
    method: &Symbol,
    sources: &mut std::collections::HashMap<String, Option<SyntaxNode>>,
) -> Result<String> {
    let unsupported = || errorf!("the signature of {}() cannot be copied", method.name);
    let owner = snapshot
        .symbol_view(&method.container)
        .ok_or_else(unsupported)?;
    let mut parameters = Vec::new();
    let mut arguments = Vec::new();
    for parameter in &method.parameters {
        if parameter.flags.has(Flags::SYNTHETIC) {
            continue;
        }
        let mut source = String::new();
        if !parameter.native_type.is_unknown() {
            let ty = resolve_native_type(&parameter.native_type, owner).ok_or_else(unsupported)?;
            source.push_str(&render_type(&ty, editor)?);
            source.push(' ');
        }
        let variadic = if parameter.flags.has(Flags::VARIADIC) {
            "..."
        } else {
            ""
        };
        let name = parameter.name.trim_start_matches('$');
        if parameter.flags.has(Flags::BY_REFERENCE) {
            source.push('&');
        }
        source.push_str(&format!("{variadic}${name}"));
        if !parameter.default_range.is_empty() {
            let root = sources
                .entry(method.path.to_string())
                .or_insert_with(|| {
                    let source = std::fs::read_to_string(method.path.as_str()).ok()?;
                    Some(LanguageId::Php.parse(&source)?.root())
                })
                .as_ref()
                .ok_or_else(unsupported)?;
            let default = match literal_default(root, parameter) {
                Some(default) => default,
                None => {
                    let (class, constant) =
                        constant_default(root, parameter, owner).ok_or_else(unsupported)?;
                    format!("{}::{constant}", editor.class_reference(&class)?)
                }
            };
            source.push_str(&format!(" = {default}"));
        }
        parameters.push(source);
        arguments.push(format!("{variadic}${name}"));
    }
    let returns = if method.native_type.is_unknown() {
        String::new()
    } else {
        let ty = resolve_native_type(&method.native_type, owner).ok_or_else(unsupported)?;
        format!(": {}", render_type(&ty, editor)?)
    };
    let body = if eq_ignore_case(&method.name, GET_DECORATED) {
        "return $this->decorated;".to_owned()
    } else {
        let call = format!(
            "$this->decorated->{}({});",
            method.name,
            arguments.join(", ")
        );
        if matches!(method.native_type.kind(), Kind::Void | Kind::Never) {
            call
        } else {
            format!("return {call}")
        }
    };
    let reference = if method.flags.has(Flags::BY_REFERENCE) {
        "&"
    } else {
        ""
    };
    let visibility = if method.visibility == Visibility::Protected {
        "protected"
    } else {
        "public"
    };
    Ok(format!(
        "{visibility} function {reference}{}({}){returns}\n{{\n    {body}\n}}",
        method.name,
        parameters.join(", ")
    ))
}
