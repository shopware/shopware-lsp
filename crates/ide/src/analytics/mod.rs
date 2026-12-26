//! Symfony analytics catalogs:
//! routes, services, Twig extensions, template usages and variables, Twig
//! components, and the local Symfony profiler request index.
//!
//! Every catalog is exposed as a custom LSP command with a JSON response.

pub mod request;

use std::collections::HashMap;

pub use swlsp_lsp::BoxError;
use swlsp_lsp::Context;
use swlsp_php_semantic::{Symbol, SymbolKind};
use swlsp_syntax::TextRange;

pub type Result<T, E = BoxError> = std::result::Result<T, E>;

/// Builds a [`BoxError`] from a formatted message.
#[macro_export]
macro_rules! errorf {
    ($($arg:tt)*) => { $crate::analytics::BoxError::from(format!($($arg)*)) };
}
pub use crate::errorf;

/// Fails with the cancellation error once the request is cancelled.
pub fn check(ctx: &Context) -> Result<()> {
    ctx.check()
        .map_err(|cancelled| BoxError::from(cancelled.to_string()))
}

pub fn is_zero<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// The `file://` URI of `path`, or an empty string for an empty path.
pub fn optional_file_uri(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    swlsp_uriutil::file_uri(path)
}

pub fn range_len(range: TextRange) -> u32 {
    u32::from(range.len())
}

pub fn range_start(range: TextRange) -> u32 {
    u32::from(range.start())
}

pub fn range_contains(range: TextRange, offset: u32) -> bool {
    offset >= u32::from(range.start()) && offset < u32::from(range.end())
}

/// Uppercased, deduplicated HTTP method names in first-seen order.
pub fn normalized_route_methods(methods: &[String]) -> Vec<String> {
    let mut result = Vec::with_capacity(methods.len());
    let mut seen = std::collections::HashSet::with_capacity(methods.len());
    for method in methods {
        let method = swlsp_textutil::uppercase(method.trim());
        if method.is_empty() || !seen.insert(method.clone()) {
            continue;
        }
        result.push(method);
    }
    result
}

/// `bytes` as text where every byte of an invalid UTF-8 sequence becomes
/// U+FFFD (unlike [`String::from_utf8_lossy`], which replaces each maximal
/// invalid sequence once), so the replacement count matches the bytes.
pub fn utf8_lossy_per_byte(bytes: &[u8]) -> String {
    let mut result = String::with_capacity(bytes.len());
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(valid) => {
                result.push_str(valid);
                return result;
            }
            Err(error) => {
                let valid = error.valid_up_to();
                // The prefix was validated by `from_utf8`.
                result.push_str(std::str::from_utf8(&rest[..valid]).unwrap_or_default());
                let invalid = error.error_len().unwrap_or(rest.len() - valid);
                for _ in 0..invalid {
                    result.push('\u{FFFD}');
                }
                rest = &rest[valid + invalid..];
            }
        }
    }
}

/// `path` relative to `root` with slash separators, or `None` when `path`
/// lies outside `root`.
pub fn relative_inside(root: &str, path: &str) -> Option<String> {
    swlsp_uriutil::filepath::rel_within(root, path)
        .map(|relative| swlsp_uriutil::filepath::to_slash(&relative))
}

/// Whether `candidate` matches the Ant-style `pattern` (`*`, `**`, `?`).
pub fn ant_path_match(pattern: &str, candidate: &str) -> bool {
    swlsp_pathmatch::ant(pattern, candidate)
}

/// One-based source lines for byte offsets, reading each file once per
/// request. Unreadable files yield line 0.
#[derive(Default)]
pub struct SourceLineResolver {
    indexes: HashMap<String, Option<(Vec<u32>, u32)>>,
}

impl SourceLineResolver {
    pub fn line(&mut self, path: &str, offset: u32) -> i64 {
        if !self.indexes.contains_key(path) {
            let loaded = std::fs::read(path).ok().map(|source| {
                let newlines = source
                    .iter()
                    .enumerate()
                    .filter(|(_, byte)| **byte == b'\n')
                    .map(|(index, _)| index as u32)
                    .collect();
                (newlines, source.len() as u32)
            });
            self.indexes.insert(path.to_owned(), loaded);
        }
        let Some((newlines, len)) = &self.indexes[path] else {
            return 0;
        };
        let offset = offset.min(*len);
        newlines.partition_point(|&position| position < offset) as i64 + 1
    }
}

/// The innermost method whose body (or declaration) contains `range`.
pub fn enclosing_template_method(symbols: &[Symbol], range: TextRange) -> Option<Symbol> {
    let start = range_start(range);
    let mut best_width = u32::MAX;
    let mut best: Option<&Symbol> = None;
    for symbol in symbols {
        if symbol.kind != SymbolKind::Method {
            continue;
        }
        let container = if range_contains(symbol.body_range, start) {
            symbol.body_range
        } else if range_contains(symbol.range, start) {
            symbol.range
        } else {
            continue;
        };
        if range_len(container) >= best_width {
            continue;
        }
        best = Some(symbol);
        best_width = range_len(container);
    }
    best.cloned()
}

#[cfg(test)]
mod tests;
