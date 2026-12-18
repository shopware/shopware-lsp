//! Lexical helpers for UTF-8 string paths.
//!
//! The scanner, its SQLite state and every indexer exchange paths as UTF-8
//! strings. These helpers clean, join and split them purely lexically (no
//! filesystem access), so persisted paths and the scanner's root containment
//! checks stay stable.

use std::borrow::Cow;
pub(crate) use swlsp_uriutil::filepath::SEPARATOR;
use swlsp_uriutil::filepath::clean_cow;
pub use swlsp_uriutil::filepath::{clean, ext};
pub(crate) const SEPARATOR_STR: &str = std::path::MAIN_SEPARATOR_STR;

/// Joins non-empty elements with the separator and cleans the result; empty
/// when every element is empty.
pub fn join(parts: &[&str]) -> String {
    let joined: Vec<&str> = parts
        .iter()
        .copied()
        .filter(|part| !part.is_empty())
        .collect();
    if joined.is_empty() {
        return String::new();
    }
    clean(&joined.join(SEPARATOR_STR))
}

pub(crate) fn path_within(root: &str, candidate: &str) -> bool {
    relative_path_within(root, candidate).is_some()
}

/// The candidate's path relative to `root` when it is the root or a
/// descendant on a path-component boundary.
pub(crate) fn relative_path_within<'a>(root: &str, candidate: &'a str) -> Option<Cow<'a, str>> {
    let root = clean_cow(root);
    let candidate = clean_cow(candidate);
    if root.as_ref() == candidate.as_ref() {
        return Some(Cow::Borrowed("."));
    }
    if candidate.len() > root.len()
        && candidate.starts_with(root.as_ref())
        && (root.ends_with(SEPARATOR) || candidate[root.len()..].starts_with(SEPARATOR))
    {
        let start = if root.ends_with(SEPARATOR) {
            root.len()
        } else {
            root.len() + SEPARATOR.len_utf8()
        };
        return Some(match candidate {
            Cow::Borrowed(text) => Cow::Borrowed(&text[start..]),
            Cow::Owned(text) => Cow::Owned(text[start..].to_owned()),
        });
    }
    // A relative root of "." contains every relative path that does not
    // escape it.
    if root.as_ref() == "."
        && !is_absolute(&candidate)
        && candidate.as_ref() != ".."
        && !(candidate.starts_with("..") && candidate[2..].starts_with(SEPARATOR))
    {
        return Some(candidate);
    }
    None
}

fn is_absolute(path: &str) -> bool {
    std::path::Path::new(path).is_absolute()
}

pub(crate) fn has_ext_fold(path: &str, wanted: &str) -> bool {
    ext(path).eq_ignore_ascii_case(wanted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_normalizes_lexically() {
        for (input, expected) in [
            ("", "."),
            ("/", "/"),
            ("a/b/../c", "a/c"),
            ("/../a", "/a"),
            ("../a/..", ".."),
            ("a//b/./c/", "a/b/c"),
            ("./", "."),
        ] {
            assert_eq!(
                clean(input),
                expected.replace('/', SEPARATOR_STR),
                "{input}"
            );
        }
    }

    #[test]
    fn ext_is_suffix_of_last_element() {
        assert_eq!(ext("a/b.php"), ".php");
        assert_eq!(ext("a.d/b"), "");
        assert_eq!(ext("a/.env"), ".env");
        assert_eq!(ext("file"), "");
    }

    #[test]
    fn relative_path_within_uses_path_component_boundaries() {
        assert_eq!(
            relative_path_within("/workspace", "/workspace").as_deref(),
            Some(".")
        );
        assert_eq!(
            relative_path_within("/workspace", "/workspace/src/a.php").as_deref(),
            Some(["src", "a.php"].join(SEPARATOR_STR).as_str())
        );
        assert_eq!(
            relative_path_within("/workspace", "/workspace-other/a.php"),
            None
        );
        assert_eq!(relative_path_within("/", "/a").as_deref(), Some("a"));
        assert_eq!(
            relative_path_within("/workspace/", "/workspace/a").as_deref(),
            Some("a")
        );
    }
}
