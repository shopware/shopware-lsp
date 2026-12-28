//! Shared checks for named Twig inputs at include and component call sites.

use std::collections::HashSet;
use swlsp_lsp::BoundFix;
use swlsp_php_semantic::{Snapshot, SymbolKind};
use swlsp_php_types::{Kind, Type};
use swlsp_suggestion::{Case, unique_closest_by};
use swlsp_syntax::TextRange;

use crate::diagnostics::EditPlan;

pub(crate) struct ArgumentEdit {
    pub title: String,
    pub range: TextRange,
    pub replacement: String,
}

impl ArgumentEdit {
    pub(crate) fn into_fix(self, source: &str) -> BoundFix {
        let plan = EditPlan::new(self.title).not_preferred().revalidate();
        if self.range.is_empty() {
            plan.insert(u32::from(self.range.start()), self.replacement)
                .into_fix()
        } else {
            let expected = source
                .get(usize::from(self.range.start())..usize::from(self.range.end()))
                .unwrap_or_default();
            plan.replace(self.range, expected, self.replacement)
                .into_fix()
        }
    }
}

/// Only one possible correction at distance one (including transpositions).
pub(super) fn typo_candidate<'a, T>(
    name: &str,
    inputs: &'a [T],
    supplied: &HashSet<&str>,
    key: impl Fn(&T) -> &str,
) -> Option<&'a T> {
    if !(3..=100).contains(&name.len()) {
        return None;
    }
    let candidates = inputs.iter().filter(|p| {
        let name = key(p);
        !supplied.contains(name) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    });
    unique_closest_by(name, candidates, Case::Sensitive, 1, |p| key(p))
}

/// Report only disjoint known types. For example, a nullable object may still
/// be the requested class, and two interfaces can share implementations.
pub(super) fn incompatible(snapshot: &Snapshot, actual: &Type, expected: &Type) -> bool {
    use Kind::*;
    if actual.kind() == Union {
        return actual
            .arguments()
            .iter()
            .all(|part| incompatible(snapshot, part, expected));
    }
    if expected.kind() == Union {
        return expected
            .arguments()
            .iter()
            .all(|part| incompatible(snapshot, actual, part));
    }
    let uncertain = |ty: &Type| {
        matches!(
            ty.kind(),
            Unknown
                | Error
                | Never
                | Mixed
                | Template
                | Conditional
                | Intersection
                | SelfType
                | Static
                | Parent
        )
    };
    let relations = snapshot.relations();
    if uncertain(actual)
        || uncertain(expected)
        || relations.is_assignable_to(actual, expected)
        || relations.is_subtype(expected, actual)
    {
        return false;
    }
    let concrete = |ty: &Type| matches!(snapshot.class_views(ty.name()).as_slice(), [class] if class.kind() == SymbolKind::Class);
    let array = |kind| {
        matches!(
            kind,
            Array | NonEmptyArray | ArrayShape | List | NonEmptyList | Iterable
        )
    };
    match (actual.kind(), expected.kind()) {
        (Object, Object) => concrete(actual) && concrete(expected),
        (left, right) if array(left) && array(right) => false,
        (Object, Iterable) | (Iterable, Object) => false,
        _ => true,
    }
}

pub(super) fn unquote_literal<'a>(text: &'a str, expected: &Type) -> Option<&'a str> {
    let value = text
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .or_else(|| text.strip_prefix('"')?.strip_suffix('"'))?;
    if expected.kind() == Kind::Union {
        return expected
            .arguments()
            .iter()
            .find_map(|part| unquote_for_kind(value, part.kind()));
    }
    unquote_for_kind(value, expected.kind())
}

fn unquote_for_kind(value: &str, kind: Kind) -> Option<&str> {
    match kind {
        Kind::Bool if matches!(value, "true" | "false") => Some(value),
        Kind::Int
            if value
                .parse::<u64>()
                .ok()
                .is_some_and(|n| n <= i64::MAX as u64 && n.to_string() == value) =>
        {
            Some(value)
        }
        _ => None,
    }
}
