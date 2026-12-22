//! Fast raw-byte pre-filtering for disk-backed call-hierarchy candidates.
//!
//! Reverse references record every syntactic mention of a symbol (imports,
//! type hints, PHPDoc, `::class`, `instanceof`, property reads, PHPUnit string
//! literals). Checking the immediate surrounding bytes before constructing a
//! `TextDocument` skips full CST parsing and `LineIndex` construction for
//! files that cannot contain an actual invocation. When a comment could sit
//! between the keyword/name and its delimiter, we conservatively fall back to
//! parsing so there are no false negatives.

use swlsp_parser_php::syntax::{
    PHP_FUNCTION_CALL, PHP_MEMBER_CALL, PHP_OBJECT_CREATION, PHP_SCOPED_CALL,
};
use swlsp_syntax::{Kind, TextRange};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SiteKind {
    /// Reference to the target callable itself (`foo()`, `$a->foo()`, `A::foo()`).
    Callable,
    /// Reference to a class whose effective constructor is the target (`new Foo()`).
    Constructor,
}

impl SiteKind {
    pub(super) fn matches_call(self, kind: Kind) -> bool {
        match self {
            Self::Callable => {
                matches!(kind, PHP_FUNCTION_CALL | PHP_MEMBER_CALL | PHP_SCOPED_CALL)
            }
            Self::Constructor => kind == PHP_OBJECT_CREATION,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CandidateSite {
    pub(super) range: TextRange,
    pub(super) kind: SiteKind,
}

impl CandidateSite {
    pub(super) fn callable(range: TextRange) -> Self {
        Self {
            range,
            kind: SiteKind::Callable,
        }
    }

    pub(super) fn constructor(range: TextRange) -> Self {
        Self {
            range,
            kind: SiteKind::Constructor,
        }
    }
}

pub(super) fn may_be_invocation(bytes: &[u8], site: CandidateSite) -> bool {
    let start = usize::from(site.range.start());
    let end = usize::from(site.range.end());
    if start >= end || end > bytes.len() {
        return false;
    }
    match site.kind {
        SiteKind::Callable => may_be_callable_invocation(bytes, end),
        SiteKind::Constructor => may_be_constructor_call(bytes, start),
    }
}

fn may_be_callable_invocation(bytes: &[u8], end: usize) -> bool {
    let mut i = end;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    match bytes.get(i).copied() {
        Some(b'(') => true,
        // A comment between the callee name and `(`: fall back to CST parsing.
        Some(b'/') if matches!(bytes.get(i + 1), Some(b'/' | b'*')) => true,
        Some(b'#') if bytes.get(i + 1) != Some(&b'[') => true,
        _ => false,
    }
}

fn may_be_constructor_call(bytes: &[u8], start: usize) -> bool {
    let mut i = start;
    loop {
        while i > 0 && matches!(bytes[i - 1], b' ' | b'\t' | b'\x0c') {
            i -= 1;
        }
        if i > 0 && matches!(bytes[i - 1], b'\n' | b'\r') {
            while i > 0 && matches!(bytes[i - 1], b'\n' | b'\r') {
                i -= 1;
            }
            let line_start = bytes[..i]
                .iter()
                .rposition(|&b| b == b'\n' || b == b'\r')
                .map_or(0, |pos| pos + 1);
            if has_line_comment_marker(&bytes[line_start..i]) {
                return true;
            }
            continue;
        }
        // A block comment right before the class name (`new /* ... */ Foo`):
        // fall back to CST parsing.
        if i >= 2 && bytes[i - 2] == b'*' && bytes[i - 1] == b'/' {
            return true;
        }
        break;
    }
    if i < 3 || !bytes[i - 3..i].eq_ignore_ascii_case(b"new") {
        return false;
    }
    i == 3 || (!is_php_ident_byte(bytes[i - 4]) && bytes[i - 4] != b'$')
}

fn has_line_comment_marker(line: &[u8]) -> bool {
    let mut i = 0;
    while i < line.len() {
        if line[i] == b'/' && line.get(i + 1) == Some(&b'/') {
            return true;
        }
        if line[i] == b'#' && line.get(i + 1) != Some(&b'[') {
            return true;
        }
        i += 1;
    }
    false
}

#[inline]
fn is_php_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range_of(source: &str, needle: &str) -> TextRange {
        let start = source.find(needle).expect(needle) as u32;
        TextRange::new(start.into(), (start + needle.len() as u32).into())
    }

    #[test]
    fn constructor_prefilter_rejects_non_instantiation_uses_and_keeps_new() {
        for source in [
            "<?php new Target();",
            "<?php NEW \\App\\Target();",
            "<?php new\n    Target();",
            "<?php new /* comment */ Target();",
            "<?php new // comment\n    Target();",
            "<?php new # comment\n    Target();",
            "<?php return new Target;",
        ] {
            let needle = if source.contains("\\App\\Target") {
                "\\App\\Target"
            } else {
                "Target"
            };
            assert!(
                may_be_invocation(
                    source.as_bytes(),
                    CandidateSite::constructor(range_of(source, needle))
                ),
                "expected constructor match for: {source}"
            );
        }

        for source in [
            "<?php use App\\Target;",
            "<?php function f(Target $x) {}",
            "<?php function f(\n    Target $x\n) {}",
            "<?php function f(\n    #[Autowire]\n    Target $x\n) {}",
            "<?php $x instanceof Target;",
            "<?php Target::class;",
            "<?php Target::create();",
            "<?php /** @param Target $x */",
            "<?php class Child extends Target {}",
            "<?php renew Target;",
            "<?php $new Target;",
        ] {
            let needle = if source.contains("App\\Target") {
                "App\\Target"
            } else {
                "Target"
            };
            assert!(
                !may_be_invocation(
                    source.as_bytes(),
                    CandidateSite::constructor(range_of(source, needle))
                ),
                "expected non-constructor rejection for: {source}"
            );
        }
    }

    #[test]
    fn callable_prefilter_requires_open_paren_or_intervening_comment() {
        for source in [
            "<?php work();",
            "<?php $a->work ();",
            "<?php A::work\n();",
            "<?php work /* comment */ ();",
            "<?php work // comment\n();",
            "<?php work # comment\n();",
        ] {
            assert!(
                may_be_invocation(
                    source.as_bytes(),
                    CandidateSite::callable(range_of(source, "work"))
                ),
                "expected callable match for: {source}"
            );
        }

        for source in [
            "<?php use function App\\work;",
            "<?php use function App\\work as alias;",
            "<?php $a->work;",
            "<?php $mock->method('work');",
            "<?php #[DataProvider('work')]",
            "<?php /** @see A::work */",
        ] {
            assert!(
                !may_be_invocation(
                    source.as_bytes(),
                    CandidateSite::callable(range_of(source, "work"))
                ),
                "expected non-callable rejection for: {source}"
            );
        }
    }
}
