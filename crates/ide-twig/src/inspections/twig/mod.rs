//! Twig template, versioning, snippet and translation inspections.

mod argument;
mod snippet;
mod strict;
mod template;
mod translation;
mod versioning;

#[cfg(test)]
mod tests;

pub use argument::{new_component_props, new_include};
pub use strict::{new_twig_dump_type, new_twig_null_access, new_twig_undefined_variable};
pub use template::new_template;
pub use translation::new_translation_inspections;
pub use versioning::new_twig_versioning;

use serde_json::{Map, Value};

pub(crate) fn map_string(values: &Map<String, Value>, key: &str) -> String {
    match values.get(key) {
        Some(Value::String(value)) => value.clone(),
        _ => String::new(),
    }
}

/// The shortest lexically equivalent form of a `/`-separated path (resolves
/// `.`, `..` and repeated slashes; empty becomes `.`).
pub(crate) fn clean_path(path: &str) -> String {
    if path.is_empty() {
        return ".".to_owned();
    }
    let rooted = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|last| *last != "..") {
                    parts.pop();
                } else if !rooted {
                    parts.push("..");
                }
            }
            _ => parts.push(part),
        }
    }
    let joined = parts.join("/");
    match (rooted, joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".to_owned(),
        (false, false) => joined,
    }
}

#[cfg(test)]
mod path_tests {
    use super::*;

    #[test]
    fn clean_path_resolves_dots_and_slashes() {
        assert_eq!(clean_path("a/../../b"), "../b");
        assert_eq!(clean_path("/a/../.."), "/");
        assert_eq!(clean_path("a//b/./c/"), "a/b/c");
        assert_eq!(clean_path(""), ".");
    }
}
