//! The configuration root of a bundle or extension class.

use swlsp_parser_php::query as php;
use swlsp_parser_php::syntax::{PHP_RETURN_STATEMENT, PHP_STRING};
use swlsp_php::NameResolver;
use swlsp_syntax::SyntaxNode;
use swlsp_textutil::case::camel_to_snake;

use crate::parser::static_config_string;

/// The root that a class with `configure()` adds options to: what
/// `$extensionAlias` or `getAlias()` says, otherwise the name of the class
/// without `Bundle` or `Extension`. `None` when the class is neither, or when
/// its code computes the name.
pub(crate) fn alias(class: &SyntaxNode, resolver: &NameResolver) -> Option<String> {
    if php::is_abstract(class) {
        return None;
    }
    let parent = resolver.resolve(php::class_extends(class).first()?);
    let name = php::class_name(class);
    if let Some(alias) = property(class, "extensionAlias") {
        return alias;
    }
    for method in php::methods(class) {
        match &*php::method_name(&method).to_ascii_lowercase() {
            "getalias" => return returned_string(&method),
            "getcontainerextension" => return None,
            _ => {}
        }
    }
    let base = if parent.ends_with("Extension") {
        name.strip_suffix("Extension")?
    } else if parent.ends_with("Bundle") || name.ends_with("Bundle") {
        name.strip_suffix("Bundle").unwrap_or(&name)
    } else {
        return None;
    };
    (!base.is_empty()).then(|| camel_to_snake(base))
}

/// The default of the property `name`: `Some(None)` when it is no literal.
fn property(class: &SyntaxNode, name: &str) -> Option<Option<String>> {
    php::properties(class)
        .into_iter()
        .find(|property| {
            php::property_variables(property)
                .iter()
                .any(|variable| php::variable_name(variable) == name)
        })
        .map(|property| {
            let value = property.children().last()?;
            static_config_string(&value).or_else(|| constant(class, &value))
        })
}

/// The literal behind `self::NAME`.
fn constant(class: &SyntaxNode, value: &SyntaxNode) -> Option<String> {
    let text = value.text().to_string();
    let name = text.trim().strip_prefix("self::")?;
    class
        .descendants()
        .filter(|node| node.kind() == PHP_STRING)
        .find(|literal| {
            literal
                .prev_sibling()
                .is_some_and(|sibling| sibling.text().to_string().trim() == name)
        })
        .as_ref()
        .and_then(static_config_string)
}

fn returned_string(method: &SyntaxNode) -> Option<String> {
    php::nodes(method, &[PHP_RETURN_STATEMENT])
        .first()?
        .children()
        .next()
        .as_ref()
        .and_then(static_config_string)
}
