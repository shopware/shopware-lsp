//! The options set in a config file, the same way for YAML and PHP.

use swlsp_parser_yaml::query as yaml;
use swlsp_syntax::{SyntaxNode, TextRange};
use swlsp_textutil::lowercase;
use swlsp_uriutil::filepath;

use crate::cursor::{Cursor, KeyPath};
use crate::{php_config, yaml as yaml_config};

/// One root that a file configures.
#[derive(Clone, Debug)]
pub struct Section {
    pub name: String,
    /// The scalar or string with the name.
    pub key: SyntaxNode,
    pub value: Option<SyntaxNode>,
}

/// An entry of a mapping, list or array.
#[derive(Clone, Debug)]
pub struct Entry {
    pub node: SyntaxNode,
    /// The key and its scalar or string, `None` in a list.
    pub key: Option<(String, SyntaxNode)>,
    pub value: Option<SyntaxNode>,
}

impl Entry {
    pub(crate) fn into_section(self) -> Option<Section> {
        let (name, key) = self.key?;
        Some(Section {
            name,
            key,
            value: self.value,
        })
    }
}

/// Whether `path` (or URI) lies below a `config` directory.
fn in_config_directory(path: &str) -> bool {
    filepath::to_slash(path).contains("/config/")
}

/// Whether `path` (or URI) is a YAML file below a `config` directory.
pub fn is_config_file(path: &str) -> bool {
    in_config_directory(path) && matches!(lowercase(filepath::ext(path)).as_str(), ".yaml" | ".yml")
}

fn is_php_file(path: &str) -> bool {
    lowercase(filepath::ext(path)) == ".php"
}

/// Whether options can be set in the file, without looking at its tree. In
/// PHP, bundles also do so outside of config files.
pub fn may_set_options(path: &str, source: &str) -> bool {
    is_config_file(path)
        || (is_php_file(path) && php_config::may_hold_options(source, in_config_directory(path)))
}

/// The roots configured in the file at `path` (or URI).
pub fn sections(path: &str, root: &SyntaxNode) -> Vec<Section> {
    if is_php_file(path) {
        return php_config::sections(root, in_config_directory(path));
    }
    let Some(root) = yaml::root_value(root).filter(|_| is_config_file(path)) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for entry in entries(&root) {
        match &entry.key {
            Some((name, _)) if name.starts_with("when@") => {
                let below = entry.value.iter().flat_map(entries);
                result.extend(below.filter_map(Entry::into_section));
            }
            _ => result.extend(entry.into_section()),
        }
    }
    result
}

/// The entries of `value` that are known: those with a computed key or merged
/// into it are left out.
pub fn entries(value: &SyntaxNode) -> Vec<Entry> {
    if yaml::is_mapping(value) {
        return yaml::pairs(value)
            .filter_map(|pair| {
                let key = yaml::pair_key(&pair)?;
                let name = yaml::scalar_value(&key);
                (name != "<<").then(|| Entry {
                    value: yaml::pair_value(&pair),
                    key: Some((name, key)),
                    node: pair,
                })
            })
            .collect();
    }
    if yaml::is_sequence(value) {
        return yaml::items(value)
            .map(|item| Entry {
                value: yaml::item_value(&item),
                key: None,
                node: item,
            })
            .collect();
    }
    php_config::entries(value)
}

/// The option key at `node` in the file at `path` (or URI): its keys, its own
/// included, and its range without quotes.
pub fn option_key_at(path: &str, node: &SyntaxNode) -> Option<(KeyPath, TextRange)> {
    if is_php_file(path) {
        php_config::option_key_at(node, in_config_directory(path))
    } else if is_config_file(path) {
        yaml_config::option_key_at(node)
    } else {
        None
    }
}

/// What is being typed at `offset` in the file at `path` (or URI).
pub fn cursor_at(path: &str, source: &str, offset: usize) -> Option<Cursor> {
    if is_php_file(path) {
        php_config::cursor_at(source, offset, in_config_directory(path))
    } else if is_config_file(path) {
        yaml_config::cursor_at(source, offset)
    } else {
        None
    }
}
