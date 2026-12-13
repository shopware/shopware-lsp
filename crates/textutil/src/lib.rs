//! Small, allocation-conscious text transforms shared by language frontends
//! and semantic analysis.

use std::borrow::Cow;

use aho_corasick::AhoCorasick;

pub mod case;
pub mod number;

pub use case::{
    eq_ignore_case, lowercase, lowercase_char, uppercase, uppercase_char, uppercase_first,
};
pub use number::{parse_int_literal, parse_uint_literal};

#[inline]
fn is_compact_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

/// Removes ASCII space, tab, carriage-return, and line-feed bytes. Borrows
/// `source` unchanged when no compaction is necessary.
pub fn compact_whitespace(source: &str) -> Cow<'_, str> {
    let bytes = source.as_bytes();
    let Some(first) = bytes.iter().position(|&byte| is_compact_whitespace(byte)) else {
        return Cow::Borrowed(source);
    };
    let mut result = String::with_capacity(source.len());
    result.push_str(&source[..first]);
    let mut start = first + 1;
    for (index, &byte) in bytes.iter().enumerate().skip(first + 1) {
        if is_compact_whitespace(byte) {
            result.push_str(&source[start..index]);
            start = index + 1;
        }
    }
    result.push_str(&source[start..]);
    Cow::Owned(result)
}

/// Searches case-insensitively for any of a fixed set of ASCII patterns
/// without normalizing or allocating a copy of the source (SIMD-accelerated
/// Aho-Corasick).
#[derive(Clone, Default)]
pub struct FoldAsciiMatcher {
    automaton: Option<AhoCorasick>,
    matches_empty: bool,
}

impl FoldAsciiMatcher {
    /// Builds a matcher.
    ///
    /// # Panics
    /// Panics when a pattern contains non-ASCII bytes.
    pub fn new<S: AsRef<str>>(patterns: &[S]) -> Self {
        let mut filtered: Vec<&str> = Vec::with_capacity(patterns.len());
        let mut matches_empty = false;
        for pattern in patterns {
            let pattern = pattern.as_ref();
            if pattern.is_empty() {
                matches_empty = true;
                continue;
            }
            assert!(
                pattern.is_ascii(),
                "folded ASCII matcher patterns must be ASCII"
            );
            filtered.push(pattern);
        }
        let automaton = (!filtered.is_empty()).then(|| {
            AhoCorasick::builder()
                .ascii_case_insensitive(true)
                .build(&filtered)
                .expect("valid ASCII Aho-Corasick patterns")
        });
        Self {
            automaton,
            matches_empty,
        }
    }

    /// Reports whether `source` contains any pattern, ignoring ASCII case.
    pub fn contains_str(&self, source: &str) -> bool {
        self.contains_bytes(source.as_bytes())
    }

    /// Reports whether `source` contains any pattern, ignoring ASCII case.
    pub fn contains_bytes(&self, source: &[u8]) -> bool {
        if self.matches_empty {
            return true;
        }
        self.automaton
            .as_ref()
            .is_some_and(|automaton| automaton.is_match(source))
    }
}

/// Searches case-insensitively for a fixed set of ASCII patterns, combining
/// each matched pattern's bitmask until `stop` returns `true` or input ends.
#[derive(Clone)]
pub struct FoldAsciiFlagMatcher {
    automaton: AhoCorasick,
    flags: Box<[u16]>,
}

impl FoldAsciiFlagMatcher {
    /// Builds a flag matcher from `(pattern, flag_bits)` pairs.
    ///
    /// # Panics
    /// Panics when any pattern is empty or contains non-ASCII bytes.
    pub fn new(patterns: &[(&str, u16)]) -> Self {
        for (pattern, _) in patterns {
            assert!(
                !pattern.is_empty() && pattern.is_ascii(),
                "folded ASCII flag patterns must be non-empty ASCII"
            );
        }
        let automaton = AhoCorasick::builder()
            .ascii_case_insensitive(true)
            .build(patterns.iter().map(|(pattern, _)| *pattern))
            .expect("valid ASCII Aho-Corasick flag patterns");
        let flags = patterns.iter().map(|(_, flag)| *flag).collect();
        Self { automaton, flags }
    }

    /// Scans `source` for non-overlapping matches, accumulating pattern flags
    /// and returning early as soon as `stop(flags)` becomes `true`.
    pub fn matches_until(&self, source: &[u8], stop: impl Fn(u16) -> bool) -> u16 {
        let mut result = 0u16;
        for matched in self.automaton.find_iter(source) {
            result |= self.flags[matched.pattern().as_usize()];
            if stop(result) {
                return result;
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_separates_thousands() {
        for (count, text) in [
            (7, "7"),
            (1000, "1,000"),
            (18412, "18,412"),
            (1234567, "1,234,567"),
        ] {
            assert_eq!(number::grouped(count), text);
        }
    }

    #[test]
    fn compact_whitespace_removes_ascii_whitespace() {
        assert_eq!(compact_whitespace(" \tFoo\\\r\nBar "), "Foo\\Bar");
        assert_eq!(compact_whitespace("Grö ße"), "Größe");
    }

    #[test]
    fn compact_whitespace_does_not_allocate_for_compact_input() {
        assert!(matches!(
            compact_whitespace("Shopware\\Core\\Product"),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn fold_ascii_matcher_finds_any_pattern() {
        let matcher = FoldAsciiMatcher::new(&["render", "template", "stream"]);
        assert!(matcher.contains_str("$this->ReNdErView()"));
        assert!(matcher.contains_bytes(b"#[TEMPLATE]"));
        assert!(matcher.contains_str("upstream response"));
        assert!(!matcher.contains_str("ordinary application source"));
        assert!(!matcher.contains_bytes(b"temp\xfflate"));

        let overlapping = FoldAsciiMatcher::new(&["he", "she", "his", "hers"]);
        assert!(overlapping.contains_str("ushers"));
        assert!(overlapping.contains_str("HISTORY"));

        let empty = FoldAsciiMatcher::new(&[""]);
        assert!(empty.contains_str(""));
        assert!(empty.contains_bytes(&[]));
    }

    #[test]
    fn fold_ascii_matcher_scans_without_allocation() {
        // Scanning takes `&self` and only reads the precomputed automaton, so
        // it cannot allocate.
        let matcher = FoldAsciiMatcher::new(&["generate", "redirecttoroute"]);
        assert!(matcher.contains_str("$this->ReDiReCtToRoUtE('route')"));
        assert!(!matcher.contains_bytes(b"ordinary application source"));
    }

    #[test]
    fn default_matcher_matches_nothing() {
        assert!(!FoldAsciiMatcher::default().contains_str("anything"));
        assert!(!FoldAsciiMatcher::new::<&str>(&[]).contains_str("anything"));
    }
}

/// Escapes `<`, `>`, `&`, `'` and `"` for HTML text and attributes.
pub fn html_escape(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            '&' => result.push_str("&amp;"),
            '\'' => result.push_str("&#39;"),
            '"' => result.push_str("&#34;"),
            other => result.push(other),
        }
    }
    result
}

#[cfg(test)]
mod html_escape_tests {
    #[test]
    fn escapes_markup_and_quotes() {
        assert_eq!(
            super::html_escape(r#"<a href="x">Tom & 'Jerry'</a>"#),
            "&lt;a href=&#34;x&#34;&gt;Tom &amp; &#39;Jerry&#39;&lt;/a&gt;"
        );
    }
}
