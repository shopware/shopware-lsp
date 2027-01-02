//! Options in PHP config files and in the PHP code that configures a bundle:
//! `return ['acme' => [...]]`, `App::config(['acme' => [...]])`,
//! `$container->extension('acme', [...])` and
//! `$container->prependExtensionConfig('acme', [...])`.

use swlsp_parser_php::query as php;
use swlsp_parser_php::syntax::{
    PHP_ARGUMENT, PHP_ARRAY, PHP_ARRAY_ITEM, PHP_MEMBER_CALL, PHP_NAME, PHP_NAMED_ARGUMENT,
    PHP_NUMBER, PHP_RETURN_STATEMENT, PHP_SCOPED_CALL, TK_ARROW, TK_ELLIPSIS,
};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};
use swlsp_textutil::lowercase;

use crate::cursor::{Cursor, KeyPath, PLACEHOLDER, Position, word_at};
use crate::entries::{Entry, Section};
use crate::parser::static_config_string;

/// The methods that take the name of a root and its options.
const EXTENSION_METHODS: &[&str] = &["extension", "prependextensionconfig", "loadfromextension"];

/// Whether `source` can hold options, before its tree is looked at.
/// `configuration` says whether it lies in a `config` directory.
pub(crate) fn may_hold_options(source: &str, configuration: bool) -> bool {
    configuration
        || source.contains("App::config(")
        || source.contains("prependExtensionConfig(")
        || source.contains("loadFromExtension(")
        || (source.contains("->extension(") && source.contains("ContainerConfigurator"))
}

/// The roots configured in a file. `configuration` is as above.
pub(crate) fn sections(root: &SyntaxNode, configuration: bool) -> Vec<Section> {
    let mut result = Vec::new();
    for node in root.descendants() {
        if node.kind() == PHP_ARRAY && is_config_root_array(&node, configuration) {
            for entry in entries(&node) {
                let Some((name, _)) = &entry.key else {
                    continue;
                };
                if name.starts_with("when@") {
                    let below = entry.value.iter().flat_map(entries);
                    result.extend(below.filter_map(Entry::into_section));
                } else {
                    result.extend(entry.into_section());
                }
            }
        } else if let Some((name, key)) = extension_name(&node) {
            result.push(Section {
                name,
                key,
                value: php::argument_expression(&node, 1),
            });
        }
    }
    result
}

/// The entries of an array. Those with a computed key and the ones that
/// `...` adds are left out.
pub(crate) fn entries(array: &SyntaxNode) -> Vec<Entry> {
    if array.kind() != PHP_ARRAY {
        return Vec::new();
    }
    php::array_items(array)
        .into_iter()
        .filter_map(|item| {
            let key = match entry_key(&item)? {
                Some(name) => Some((name, php::array_item_key(&item)?)),
                None => None,
            };
            Some(Entry {
                value: php::array_item_value(&item),
                key,
                node: item,
            })
        })
        .collect()
}

/// The key of an array item, `Some(None)` in a list, `None` when computed.
fn entry_key(item: &SyntaxNode) -> Option<Option<String>> {
    if item.child_token_of_kind(TK_ELLIPSIS).is_some() {
        return None;
    }
    if item.child_token_of_kind(TK_ARROW).is_none() {
        return Some(None);
    }
    let key = php::array_item_key(item)?;
    if key.kind() == PHP_NUMBER {
        return Some(None);
    }
    static_config_string(&key).map(Some)
}

/// The option key at `node`: its keys, its own included, and its range
/// without quotes.
pub(crate) fn option_key_at(
    node: &SyntaxNode,
    configuration: bool,
) -> Option<(KeyPath, TextRange)> {
    let literal = php::string_at(node)?;
    if extension_call_at(&literal).is_some() {
        let name = static_config_string(&literal).filter(|name| !name.is_empty())?;
        return Some((vec![Some(name)], php::string_content_range(&literal)));
    }
    let item = literal
        .parent()
        .filter(|item| php::array_item_key(item).as_ref() == Some(&literal))?;
    let mut keys = keys_to(&item.parent()?, configuration)?;
    keys.push(Some(static_config_string(&literal)?));
    (!matches!(&keys[..], [Some(name)] if name.starts_with("when@")))
        .then(|| (keys, php::string_content_range(&literal)))
}

/// The keys that lead to `array`, `None` when it holds no options.
fn keys_to(array: &SyntaxNode, configuration: bool) -> Option<KeyPath> {
    let mut keys = KeyPath::new();
    let mut array = array.clone();
    loop {
        if is_config_entries_array_in(&array, configuration) {
            break;
        }
        if let Some(call) = php::call_at(&array)
            && php::argument_expression(&call, 1).as_ref() == Some(&array)
            && let Some((name, _)) = extension_name(&call)
        {
            keys.push(Some(name));
            break;
        }
        let item = array
            .parent()
            .filter(|item| php::array_item_value(item).as_ref() == Some(&array))?;
        keys.push(entry_key(&item)?);
        array = item.parent()?;
    }
    keys.reverse();
    Some(keys)
}

/// The name of a root and where it stands, when `call` configures one.
fn extension_name(call: &SyntaxNode) -> Option<(String, SyntaxNode)> {
    if call.kind() != PHP_MEMBER_CALL {
        return None;
    }
    let literal = php::argument_expression(call, 0)?;
    extension_call_at(&literal)?;
    let name = static_config_string(&literal).filter(|name| !name.is_empty())?;
    Some((name, literal))
}

/// The call that configures the root named by its argument `name`.
pub(crate) fn extension_call_at(name: &SyntaxNode) -> Option<SyntaxNode> {
    let call = name
        .parent()
        .filter(|argument| matches!(argument.kind(), PHP_ARGUMENT | PHP_NAMED_ARGUMENT))
        .and_then(|argument| php::call_at(&argument))?;
    let method = lowercase(&php::call_method_name(&call));
    (call.kind() == PHP_MEMBER_CALL
        && EXTENSION_METHODS.contains(&&*method)
        && php::argument_expression(&call, 0).as_ref() == Some(name)
        // Other classes have such a method too.
        && (method != "extension"
            || call
                .ancestors()
                .last()
                .is_some_and(|root| root.text().to_string().contains("ContainerConfigurator"))))
    .then_some(call)
}

/// Whether the keys of `array` are names of roots, also below `when@env`.
pub(crate) fn is_config_entries_array(array: &SyntaxNode) -> bool {
    is_config_entries_array_in(array, true)
}

fn is_config_entries_array_in(array: &SyntaxNode, configuration: bool) -> bool {
    if is_config_root_array(array, configuration) {
        return true;
    }
    parent_array_item(array).is_some_and(|item| {
        php::array_item_value(&item).as_ref() == Some(array)
            && php::array_item_key(&item)
                .and_then(|key| static_config_string(&key))
                .is_some_and(|key| key.starts_with("when@"))
            && item
                .parent()
                .is_some_and(|array| is_config_root_array(&array, configuration))
    })
}

/// The argument of `App::config()`, or what a config file returns, be it at
/// once or from the closure that it returns.
fn is_config_root_array(array: &SyntaxNode, configuration: bool) -> bool {
    if array.kind() != PHP_ARRAY {
        return false;
    }
    let returned = |node: &SyntaxNode| {
        node.parent()
            .filter(|parent| parent.kind() == PHP_RETURN_STATEMENT)
    };
    if configuration && let Some(statement) = returned(array) {
        return match php::function_like_at(&statement) {
            None => true,
            Some(function) => returned(&function)
                .is_some_and(|statement| php::function_like_at(&statement).is_none()),
        };
    }
    php::call_at(array).is_some_and(|call| {
        call.kind() == PHP_SCOPED_CALL
            && php::call_method_name(&call).eq_ignore_ascii_case("config")
            && php::call_receiver(&call)
                .is_some_and(|class| php::name_value(&class).rsplit('\\').next() == Some("App"))
            && php::argument_expression(&call, 0).as_ref() == Some(array)
    })
}

pub(crate) fn parent_array_item(node: &SyntaxNode) -> Option<SyntaxNode> {
    node.parent()
        .filter(|parent| parent.kind() == PHP_ARRAY_ITEM)
}

/// Finds what is typed at `offset`. Quotes may still be open and commas
/// missing there, so the word is replaced by a name in a copy, and the tree
/// of that tells where it belongs.
pub(crate) fn cursor_at(source: &str, offset: usize, configuration: bool) -> Option<Cursor> {
    if !source.is_char_boundary(offset) || !may_hold_options(source, configuration) {
        return None;
    }
    let (start, end) = word_at(source, offset);
    // Variables, constants of classes, calls and the rest of a longer string.
    let word = source[start..end].trim_matches(['\'', '"']);
    if !word
        .chars()
        .all(|char| char.is_alphanumeric() || "_-.@%/".contains(char))
        || source[..start].ends_with([':', '$', '>', '\\', '\'', '"'])
    {
        return None;
    }
    let after = source[end..].trim_start();
    let suffix = if after.starts_with([',', ']', ')']) || after.starts_with("=>") {
        ""
    } else {
        ","
    };
    let copy = [&source[..start], PLACEHOLDER, suffix, &source[end..]].concat();
    let name = swlsp_parser_php::parse(&copy)
        .root()
        .node_at(TextSize::from(start as u32))?
        .ancestors()
        .find(|node| node.kind() == PHP_NAME)
        .filter(|name| php::name_value(name) == PLACEHOLDER)?;
    let range = TextRange::new(TextSize::from(start as u32), TextSize::from(end as u32));
    if extension_call_at(&name).is_some() {
        return Some(Cursor {
            position: Position::Root,
            path: KeyPath::new(),
            range,
        });
    }
    let item = parent_array_item(&name)?;
    let array = item.parent()?;
    let mut path = keys_to(&array, configuration)?;
    let is_key = php::array_item_key(&item).as_ref() == Some(&name);
    if !is_key && item.child_token_of_kind(TK_ARROW).is_some() {
        path.push(entry_key(&item)?);
        return Some(Cursor {
            position: Position::Value,
            path,
            range,
        });
    }
    let siblings = entries(&array)
        .into_iter()
        .filter_map(|entry| Some(entry.key?.0))
        .collect();
    Some(Cursor {
        position: if is_key {
            Position::Key {
                siblings,
                complete: true,
                item: false,
            }
        } else {
            Position::Entry { siblings }
        },
        path,
        range,
    })
}

/// A YAML scalar as written by the options as a PHP literal.
pub fn php_literal(scalar: &str) -> String {
    let text = match scalar
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
    {
        Some(quoted) => quoted.replace("''", "'"),
        None if matches!(scalar, "true" | "false" | "null")
            || swlsp_parser_yaml::query::is_yaml_float(scalar) =>
        {
            return scalar.to_owned();
        }
        None => scalar.to_owned(),
    };
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}
