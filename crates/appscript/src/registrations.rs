//! Explicit app records can register a script under a different hook from
//! its directory. Resolve only static paths relative to the declaring PHP file.
use std::collections::{BTreeMap, BTreeSet};

use swlsp_indexer::Result;
use swlsp_parser_php::{query, syntax::*};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_uriutil::filepath;

use super::{Index, script_hook_name};

impl Index {
    /// Conflicting registrations give no single hook context.
    pub fn hook_for_script(&self, path: &str) -> Result<Option<String>> {
        let Some(inferred) = script_hook_name(path) else {
            return Ok(None);
        };
        let records = self
            .registrations
            .get_values_view(&filepath::normalized_key(path))?;
        let mut names = records.iter().flatten();
        let Some(first) = names.next() else {
            return Ok(Some(inferred));
        };
        Ok(names.all(|name| name == first).then(|| first.clone()))
    }
}

pub(super) fn extract(path: &str, root: &SyntaxNode) -> Vec<(String, Vec<String>)> {
    let mut scripts = BTreeMap::<String, BTreeSet<String>>::new();
    for app in query::arrays(root) {
        let Some(entries) = field(&app, "scripts").filter(|v| v.kind() == PHP_ARRAY) else {
            continue;
        };
        let Some(dir) = field(&app, "path").and_then(|node| app_dir(path, &node)) else {
            continue;
        };
        for item in query::array_items(&entries) {
            let Some(record) = query::array_item_value(&item).filter(|v| v.kind() == PHP_ARRAY)
            else {
                continue;
            };
            let (Some(name), Some(hook)) = (
                field(&record, "name").and_then(|v| literal(&v)),
                field(&record, "hook").and_then(|v| literal(&v)),
            ) else {
                continue;
            };
            if !name.ends_with(".twig") || !super::valid_script_relative(&name) {
                continue;
            }
            let script = filepath::join(&[dir.as_str(), "Resources", "scripts", &name]);
            scripts
                .entry(filepath::normalized_key(&script))
                .or_default()
                .insert(hook);
        }
    }
    scripts
        .into_iter()
        .map(|(key, hooks)| (key, hooks.into_iter().collect()))
        .collect()
}

fn field(array: &SyntaxNode, name: &str) -> Option<SyntaxNode> {
    query::array_items(array).into_iter().find_map(|item| {
        let key = query::array_item_key(&item)?;
        (key.kind() == PHP_STRING && query::string_value(&key) == name)
            .then(|| query::array_item_value(&item))?
    })
}

fn literal(node: &SyntaxNode) -> Option<String> {
    if node.kind() != PHP_STRING {
        return None;
    }
    let value = query::string_value(node);
    (!value.is_empty() && !value.contains(['$', '\\'])).then_some(value)
}

fn app_dir(path: &str, node: &SyntaxNode) -> Option<String> {
    let is_dir = |v: &SyntaxNode| {
        v.kind() == PHP_NAME && query::name_value(v).eq_ignore_ascii_case("__DIR__")
    };
    if is_dir(node) {
        return Some(filepath::dir(path));
    }
    if node.kind() != PHP_BINARY_EXPRESSION || node.child_token_of_kind(TK_OPERATOR)?.text() != "."
    {
        return None;
    }
    let mut operands = node.children();
    if !is_dir(&operands.next()?) {
        return None;
    }
    let suffix = literal(&operands.next()?)?;
    suffix
        .starts_with('/')
        .then(|| format!("{}{suffix}", filepath::dir(path)))
}
