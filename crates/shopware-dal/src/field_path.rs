//! Traversal of literal DAL field paths. Callers supply the literal's byte
//! range and decide whether their syntax permits an entity prefix.
use swlsp_syntax::{TextRange, TextSize};

use crate::{Definition, Field, association_target, entity_definition, follow_associations};

/// The entity a field path starts at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CriteriaRoot {
    pub entity: String,
    /// Associations already entered through `getAssociation('…')` before the
    /// path in the string begins.
    pub associations: Vec<String>,
}

impl CriteriaRoot {
    pub fn field_at<'s, 'd>(
        &self,
        definitions: &'d [Definition],
        path: FieldPath<'s>,
        offset: u32,
    ) -> Option<FieldStep<'s, 'd>> {
        path.resolve_scoped_at(
            definitions,
            &self.entity,
            &self.associations,
            self.associations.is_empty(),
            offset,
        )
    }
}

#[derive(Clone, Copy)]
pub struct FieldPath<'s> {
    pub value: &'s str,
    pub start: TextSize,
}

#[derive(Clone, Copy)]
pub struct FieldSegment<'s> {
    pub name: &'s str,
    pub range: TextRange,
    pub has_suffix: bool,
}

/// One segment and the definition it is looked up on. A missing field is
/// still useful for completion and diagnostics, but cannot own a child.
#[derive(Clone, Copy)]
pub struct FieldStep<'s, 'd> {
    pub segment: FieldSegment<'s>,
    pub definition: &'d Definition,
    pub entity_prefix: bool,
    pub field: Option<&'d Field>,
}

/// Distinguish missing scope information from a path that contradicts
/// indexed declarations. Only the former permits global field lookup.
#[derive(Clone, Copy)]
pub enum FieldResolution<'s, 'd> {
    Scoped(FieldStep<'s, 'd>),
    UnknownRoot,
    Unresolved,
}

impl<'s, 'd> FieldResolution<'s, 'd> {
    pub fn step(self) -> Option<FieldStep<'s, 'd>> {
        match self {
            Self::Scoped(step) => Some(step),
            Self::UnknownRoot | Self::Unresolved => None,
        }
    }
}

impl<'s> FieldPath<'s> {
    pub fn in_source(source: &'s str, range: TextRange) -> Option<Self> {
        Some(Self {
            value: source.get(usize::from(range.start())..usize::from(range.end()))?,
            start: range.start(),
        })
    }

    /// Split a leading entity or association from the remaining literal.
    pub fn split_first(self) -> Option<(&'s str, Self)> {
        let (head, value) = self.value.split_once('.')?;
        let start = self.start + TextSize::of(head) + TextSize::from(1);
        Some((head, Self { value, start }))
    }

    /// Completion can run inside an unfinished string. A diagnostic must
    /// wait until the closing quote is present.
    pub fn is_closed_literal(self, source: &str) -> bool {
        let start = usize::from(self.start);
        let Some(quote) = start.checked_sub(1).and_then(|i| source.as_bytes().get(i)) else {
            return false;
        };
        matches!(quote, b'\'' | b'"' | b'\x60')
            && source.as_bytes().get(start + self.value.len()) == Some(quote)
    }

    /// Include the empty segment after a trailing dot while typing.
    pub fn segments(self) -> impl Iterator<Item = FieldSegment<'s>> {
        let mut start = self.start;
        let end = self.start + TextSize::of(self.value);
        self.value.split('.').map(move |name| {
            let range = TextRange::at(start, TextSize::of(name));
            let has_suffix = range.end() < end;
            if has_suffix {
                start = range.end() + TextSize::from(1);
            }
            FieldSegment {
                name,
                range,
                has_suffix,
            }
        })
    }

    pub fn segment_at(self, offset: u32) -> Option<FieldSegment<'s>> {
        self.segments()
            .find(|segment| segment.range.contains_inclusive(offset.into()))
    }

    /// Walk to the first missing field, scalar or unresolved association.
    /// Only the first segment can be an explicit root entity.
    pub fn walk<'d>(
        self,
        definitions: &'d [Definition],
        root: &'d Definition,
        allow_entity_prefix: bool,
    ) -> impl Iterator<Item = FieldStep<'s, 'd>> {
        self.segments().scan(Some(root), move |current, segment| {
            let definition = (*current)?;
            let entity_prefix = allow_entity_prefix
                && segment.range.start() == self.start
                && segment.has_suffix
                && segment.name == definition.name;
            let field = if entity_prefix {
                None
            } else {
                let field = definition.fields.iter().find(|f| f.name == segment.name);
                if segment.has_suffix {
                    *current = field.and_then(|field| association_target(definitions, field));
                }
                field
            };
            Some(FieldStep {
                segment,
                definition,
                entity_prefix,
                field,
            })
        })
    }

    pub fn resolve_at<'d>(
        self,
        definitions: &'d [Definition],
        root: &'d Definition,
        allow_entity_prefix: bool,
        offset: u32,
    ) -> Option<FieldStep<'s, 'd>> {
        self.walk(definitions, root, allow_entity_prefix)
            .find(|step| step.segment.range.contains_inclusive(offset.into()))
    }

    /// A project may declare the same entity in several classes. Keep the
    /// owners reached along the path instead of picking the first definition.
    pub fn resolve_scoped_at<'d>(
        self,
        definitions: &'d [Definition],
        entity: &str,
        associations: &[String],
        allow_entity_prefix: bool,
        offset: u32,
    ) -> Option<FieldStep<'s, 'd>> {
        let preferred = entity_definition(definitions, entity)?;
        let steps = definitions
            .iter()
            .filter(|root| root.name == entity && root.kind == preferred.kind)
            .filter_map(|root| follow_associations(definitions, root, associations))
            .filter_map(|root| self.resolve_at(definitions, root, allow_entity_prefix, offset));
        unique_step(steps)
    }

    /// Without a known repository, a qualified path can still identify its
    /// entity. For an unqualified path such as manufacturer.name, only narrow
    /// the suffix to a unique owner. Several associations can share a name
    /// while only one of their targets declares the selected field.
    pub fn unscoped_at<'d>(
        self,
        definitions: &'d [Definition],
        offset: u32,
        cancelled: impl Fn() -> bool,
    ) -> FieldResolution<'s, 'd> {
        if let Some((head, _)) = self.split_first()
            && !head.is_empty()
            && definitions.iter().any(|root| root.name == head)
        {
            return self
                .resolve_scoped_at(definitions, head, &[], true, offset)
                .map_or(FieldResolution::Unresolved, FieldResolution::Scoped);
        }
        self.unscoped_relative_at(definitions, offset, cancelled)
    }

    /// Relative paths always start with a field, even when an association
    /// has the same name as an indexed entity.
    pub fn unscoped_relative_at<'d>(
        self,
        definitions: &'d [Definition],
        offset: u32,
        cancelled: impl Fn() -> bool,
    ) -> FieldResolution<'s, 'd> {
        use FieldResolution::{Scoped, UnknownRoot, Unresolved};

        let Some((head, suffix)) = self.split_first() else {
            return UnknownRoot;
        };
        if head.is_empty() {
            return Unresolved;
        }
        if TextSize::from(offset) < suffix.start {
            return UnknownRoot;
        }
        let mut known = false;
        let mut candidates = Vec::new();
        for definition in definitions {
            if cancelled() {
                return Unresolved;
            }
            for field in definition.fields.iter().filter(|f| f.name == head) {
                known = true;
                if !field.association {
                    // Another entity declares `head` as a value/JSON/object field;
                    // trailing segments could be arbitrary JSON keys on that entity.
                    return Unresolved;
                }
                let Some(next) = association_target(definitions, field) else {
                    return Unresolved;
                };
                if let Some(step) = suffix.resolve_at(definitions, next, false, offset) {
                    candidates.push(step);
                }
            }
        }
        if !known {
            return UnknownRoot;
        }
        unique_step(candidates.into_iter()).map_or(Unresolved, Scoped)
    }
}

/// Paths that converge on the same owner support completion even when the
/// field is unfinished. Across distinct owners require one exact field.
fn unique_step<'s, 'd>(
    mut steps: impl Iterator<Item = FieldStep<'s, 'd>>,
) -> Option<FieldStep<'s, 'd>> {
    let first = steps.next()?;
    let mut others = steps
        .filter(|step| !std::ptr::eq(first.definition, step.definition))
        .peekable();
    if others.peek().is_none() {
        return Some(first);
    }
    let mut exact = std::iter::once(first)
        .chain(others)
        .filter(|step| step.field.is_some());
    let selected = exact.next()?;
    exact
        .all(|step| std::ptr::eq(selected.definition, step.definition))
        .then_some(selected)
}

/// Prefer an entity over another kind of record with the same name, but do
/// not choose arbitrarily between definitions of the same kind.
pub fn unique_entity_definition<'a>(
    definitions: &'a [Definition],
    name: &str,
) -> Option<&'a Definition> {
    let selected = entity_definition(definitions, name)?;
    let ambiguous = definitions
        .iter()
        .filter(|d| d.name == name && d.kind == selected.kind)
        .nth(1)
        .is_some();
    (!ambiguous).then_some(selected)
}

#[cfg(test)]
mod tests;
