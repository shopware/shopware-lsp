//! Resolve script API names in the PHP file that declares them.
use std::collections::BTreeMap;

use swlsp_indexer::ParsedFile;
use swlsp_parser_php::query;
use swlsp_parser_php::syntax::*;
use swlsp_php_resolver::{NameContext, parse_use_declaration};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use super::{ExtractedScripts, Facade, Hook, PreparedScripts};

pub(super) fn extract_scripts(file: &ParsedFile) -> PreparedScripts {
    if file.extension() != ".php" {
        return PreparedScripts(None);
    }
    let source = file.source();
    let registrations =
        source.contains("scripts") && source.contains(".twig") && source.contains("hook");
    if !registrations && !source.contains("Hook") && !source.contains("Facade") {
        return PreparedScripts(Some(ExtractedScripts::default()));
    }
    let Some(tree) = file.syntax_tree() else {
        return PreparedScripts(None);
    };
    let root = tree.root();
    let names = std::cell::OnceCell::new();
    let mut hooks = BTreeMap::new();
    let mut facades = BTreeMap::new();
    for class in query::classes(&root) {
        let short = query::class_name(&class);
        let hook = short.ends_with("Hook");
        let parents = query::class_extends(&class);
        if !hook
            && !short.ends_with("HookFactory")
            && !short.ends_with("FacadeFactory")
            && !parents.iter().any(|p| p.ends_with("HookServiceFactory"))
        {
            continue;
        }
        let names = names.get_or_init(|| {
            let mut names = NameContext::new(&query::namespace(&root));
            for declaration in query::use_declarations(&root) {
                for import in parse_use_declaration(&declaration.text_string()) {
                    names.add_import(&import);
                }
            }
            names
        });
        let class_name = names.resolve_class(&short);
        let parent = parents
            .first()
            .map(|p| names.resolve_class(p))
            .unwrap_or_default();
        let (line, _) = file
            .line_index()
            .position(class.range_trimmed_trivia().start().into());
        if hook {
            let mut value = Hook {
                class: class_name.clone(),
                parent,
                file: file.path().to_owned(),
                line: line + 1,
                ..Hook::default()
            };
            read_hook(&class, names, &mut value);
            hooks.insert(class_name, value);
        } else {
            let name = method_literal(&class).unwrap_or_default();
            if name.is_empty() && parent.is_empty() {
                continue;
            }
            let value = Facade {
                name,
                class: class_name.clone(),
                parent,
                file: file.path().to_owned(),
                line: line + 1,
                default: short == "AclFacadeHookFactory",
                implementation: constructed_facade(&class, names).unwrap_or_default(),
            };
            facades.insert(class_name, value);
        }
    }
    PreparedScripts(Some(ExtractedScripts {
        registrations: if registrations {
            super::registrations::extract(file.path(), &root)
        } else {
            Vec::new()
        },
        hooks: hooks.into_iter().collect(),
        facades: facades.into_iter().collect(),
    }))
}

fn read_hook(class: &SyntaxNode, names: &NameContext, hook: &mut Hook) {
    if let Some(body) = query::class_body(class) {
        for declaration in body
            .children()
            .filter(|n| n.kind() == PHP_CLASS_CONST_DECLARATION)
        {
            let constants = query::constant_names(&declaration);
            let [constant] = constants.as_slice() else {
                continue;
            };
            let literal = || {
                query::direct_child(&declaration, PHP_STRING)
                    .map(|n| query::string_value(&n))
                    .unwrap_or_default()
            };
            match query::name_value(constant).as_str() {
                "HOOK_NAME" => hook.name = literal(),
                "FUNCTION_NAME" => hook.function_name = literal(),
                "FUNCTIONS" => hook.functions = class_list(&declaration, names),
                _ => {}
            }
        }
    }
    // getName() may format HOOK_NAME with str_replace or concatenate a suffix.
    if hook.name.is_empty() {
        hook.name = method_literal(class).unwrap_or_default();
    }
    if let Some(method) = method(class, "getServiceIds") {
        hook.service_factories = class_list(&method, names);
    }
}

fn class_list(node: &SyntaxNode, names: &NameContext) -> Vec<String> {
    let mut classes = Vec::new();
    for access in node
        .descendants()
        .filter(|n| matches!(n.kind(), PHP_SCOPED_ACCESS | PHP_MEMBER_ACCESS))
    {
        let class = names.resolve_class(&query::class_constant_name(&access));
        if !class.is_empty() && !classes.contains(&class) {
            classes.push(class);
        }
    }
    classes
}

fn method(class: &SyntaxNode, name: &str) -> Option<SyntaxNode> {
    query::methods(class)
        .into_iter()
        .find(|m| query::method_name(m) == name)
}

fn method_literal(class: &SyntaxNode) -> Option<String> {
    let method = method(class, "getName")?;
    let value = method
        .descendants()
        .find(|n| n.kind() == PHP_RETURN_STATEMENT)?
        .first_child()?;
    (value.kind() == PHP_STRING).then(|| query::string_value(&value))
}

// A decorating factory can declare a base return type while constructing a
// more specific facade. Leave indirect and conditional returns to PHP.
fn constructed_facade(class: &SyntaxNode, names: &NameContext) -> Option<String> {
    let method = method(class, "factory")?;
    let mut returns = method
        .descendants()
        .filter(|n| n.kind() == PHP_RETURN_STATEMENT);
    let value = returns.next()?.first_child()?;
    if returns.next().is_some() || value.kind() != PHP_OBJECT_CREATION {
        return None;
    }
    let name = query::object_class_name(&value);
    (!matches!(name.as_str(), "" | "self" | "static" | "parent"))
        .then(|| names.resolve_class(&name))
}
