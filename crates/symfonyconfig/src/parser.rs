use std::collections::HashSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use swlsp_parser_php::query;
use swlsp_parser_php::syntax::{
    PHP_ARROW_FUNCTION, PHP_CLOSURE, PHP_NAME, PHP_RETURN_STATEMENT, PHP_STRING,
};
use swlsp_php::NameResolver;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};
use swlsp_textutil::lowercase;

use crate::bundle;
use crate::option::ConfigOption;
use crate::tree::{Configurator, Name};

const TREE_BUILDER_CLASS: &str = "Symfony\\Component\\Config\\Definition\\Builder\\TreeBuilder";
const CONFIGURATOR_CLASS: &str =
    "Symfony\\Component\\Config\\Definition\\Configurator\\DefinitionConfigurator";

/// A configuration root declared by a bundle's `getConfigTreeBuilder()` or
/// `configure()`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Root {
    pub name: String,
    pub class: String,
    pub file: String,
    #[serde(with = "range_serde")]
    pub range: TextRange,
    /// The root and all options below it, sorted by path.
    #[serde(default)]
    pub options: Arc<[ConfigOption]>,
    /// The files with more options, as absolute paths or glob patterns.
    #[serde(default)]
    pub imports: Vec<String>,
}

/// A file that returns a closure for `$definition->import()`. The bundle that
/// imports it gives its root the name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Definition {
    /// The root named [`ROOT`] and all options below it, sorted by path.
    pub options: Arc<[ConfigOption]>,
    /// Like [`Root::imports`].
    pub imports: Vec<String>,
}

/// The name of the root in a [`Definition`].
pub(crate) const ROOT: &str = "$root";

/// Whether a PHP file can declare configuration options.
pub(crate) fn may_declare_options(source: &str) -> bool {
    source.contains("DefinitionConfigurator")
        || (source.contains("getConfigTreeBuilder") && source.contains("TreeBuilder"))
}

/// Roots named by `new TreeBuilder('name')` or the legacy `->root('name')`
/// inside each class's `getConfigTreeBuilder()`, and the ones of bundles and
/// extensions with `configure(DefinitionConfigurator $definition)`.
pub fn roots_in_php(path: &str, root: &SyntaxNode) -> Vec<Root> {
    if !may_declare_options(&root.text().to_string()) {
        return Vec::new();
    }
    let resolver = NameResolver::new(root);
    let mut result = Vec::new();
    for class in query::classes(root) {
        let class_name = unprefixed(&resolver.resolve(&query::class_name(&class))).to_owned();
        for method in query::methods(&class) {
            let method_name = query::method_name(&method);
            let (name, range, configurator) =
                if method_name.eq_ignore_ascii_case("getConfigTreeBuilder") {
                    let Some((name, range)) = tree_root_in_method(&method, &resolver) else {
                        continue;
                    };
                    (name, range, None)
                } else if method_name.eq_ignore_ascii_case("configure") {
                    let (Some(position), Some(name)) = (
                        configurator_position(&method, &resolver),
                        bundle::alias(&class, &resolver),
                    ) else {
                        continue;
                    };
                    let range = method
                        .children()
                        .find(|child| child.kind() == PHP_NAME)
                        .map_or_else(|| method.text_range(), |name| name.range_trimmed_trivia());
                    let root = Name {
                        key: name.clone(),
                        range,
                    };
                    let configurator = Configurator {
                        function: method,
                        position,
                        root,
                    };
                    (name, range, Some(configurator))
                } else {
                    continue;
                };
            let (options, imports) = read_tree(&class, &resolver, configurator, path, &name);
            result.push(Root {
                name,
                options,
                class: class_name.clone(),
                file: path.to_owned(),
                range,
                imports,
            });
        }
    }
    unique_roots(result)
}

/// The options that a file declares for the bundle that imports it:
/// `return static function (DefinitionConfigurator $definition) { ... }`.
pub(crate) fn definition_in_php(path: &str, root: &SyntaxNode) -> Option<Definition> {
    let closure = root
        .children()
        .filter(|statement| statement.kind() == PHP_RETURN_STATEMENT)
        .find_map(|statement| {
            statement
                .children()
                .find(|value| matches!(value.kind(), PHP_CLOSURE | PHP_ARROW_FUNCTION))
        })?;
    let resolver = NameResolver::new(root);
    let position = configurator_position(&closure, &resolver)?;
    let configurator = Configurator {
        root: Name {
            key: ROOT.to_owned(),
            range: closure.range_trimmed_trivia(),
        },
        function: closure,
        position,
    };
    let (options, imports) = read_tree(root, &resolver, Some(configurator), path, ROOT);
    Some(Definition { options, imports })
}

/// The tree named `name` in `scope` and the files it imports.
fn read_tree(
    scope: &SyntaxNode,
    resolver: &NameResolver,
    configurator: Option<Configurator>,
    path: &str,
    name: &str,
) -> (Arc<[ConfigOption]>, Vec<String>) {
    let root = configurator
        .as_ref()
        .map(|configurator| configurator.root.clone());
    let declarations = crate::tree::declarations(scope, resolver, configurator, path);
    let mut options = declarations.options;
    options.retain(|option| option.path.first().is_some_and(|root| root == name));
    // Everything can stand in the imported files.
    if let Some(root) = root
        && options.first().is_none_or(|option| option.path.len() > 1)
    {
        options.insert(
            0,
            ConfigOption {
                path: vec![root.key],
                range: root.range,
                ..ConfigOption::default()
            },
        );
    }
    if let Some(root) = options.first_mut()
        && declarations.imports.contains(&None)
    {
        root.open = true;
    }
    let imports = declarations.imports.into_iter().flatten().collect();
    (options.into(), imports)
}

/// The position of the parameter that receives the tree to fill.
fn configurator_position(function: &SyntaxNode, resolver: &NameResolver) -> Option<usize> {
    query::parameters(function).position(|parameter| {
        unprefixed(&resolver.resolve(&query::parameter_type(&parameter)))
            .eq_ignore_ascii_case(CONFIGURATOR_CLASS)
    })
}

pub(crate) fn unprefixed(name: &str) -> &str {
    name.strip_prefix('\\').unwrap_or(name)
}

fn tree_root_in_method(
    method: &SyntaxNode,
    resolver: &NameResolver,
) -> Option<(String, TextRange)> {
    let mut has_tree_builder = false;
    for object in query::object_creations(method, &[]) {
        let class_name = resolver.resolve(&query::object_class_name(&object));
        if query::function_like_at(&object).as_ref() != Some(method)
            || !unprefixed(&class_name).eq_ignore_ascii_case(TREE_BUILDER_CLASS)
        {
            continue;
        }
        has_tree_builder = true;
        if let Some(found) = static_argument(&object) {
            return Some(found);
        }
    }
    if !has_tree_builder {
        return None;
    }
    query::calls(method, &[])
        .into_iter()
        .filter(|call| {
            query::function_like_at(call).as_ref() == Some(method)
                && query::call_method_name(call).eq_ignore_ascii_case("root")
        })
        .find_map(|call| static_argument(&call))
}

fn static_argument(call: &SyntaxNode) -> Option<(String, TextRange)> {
    let node = query::argument_expression(call, 0)?;
    let value = static_config_string(&node).filter(|value| !value.is_empty())?;
    Some((value, query::string_content_range(&node)))
}

/// The value of a single- or double-quoted string literal without
/// interpolation.
pub(crate) fn static_config_string(node: &SyntaxNode) -> Option<String> {
    if node.kind() != PHP_STRING {
        return None;
    }
    let text = node.text().to_string();
    let bytes = text.trim().as_bytes();
    if bytes.len() < 2 || !matches!(bytes[0], b'\'' | b'"') || bytes[bytes.len() - 1] != bytes[0] {
        return None;
    }
    if bytes[0] == b'"' && bytes[1..bytes.len() - 1].contains(&b'$') {
        return None;
    }
    Some(query::string_value(node))
}

fn unique_roots(values: Vec<Root>) -> Vec<Root> {
    let mut seen = HashSet::new();
    values
        .into_iter()
        .filter(|value| {
            !value.name.is_empty()
                && seen.insert((lowercase(&value.name), value.file.clone(), value.range))
        })
        .collect()
}

pub(crate) mod range_serde {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use swlsp_syntax::TextRange;

    pub fn serialize<S: Serializer>(value: &TextRange, serializer: S) -> Result<S::Ok, S::Error> {
        (u32::from(value.start()), u32::from(value.end())).serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<TextRange, D::Error> {
        let (start, end) = <(u32, u32)>::deserialize(deserializer)?;
        if start > end {
            return Err(serde::de::Error::custom("invalid text range"));
        }
        Ok(TextRange::new(start.into(), end.into()))
    }
}
