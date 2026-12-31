//! Shared field-path validation for repository criteria in every language.
use swlsp_shopware_dal::{
    CriteriaRoot, Definition, Deprecation, Field, FieldPath, association_target, entity_candidates,
    follow_associations, unique_entity_definition,
};
use swlsp_suggestion::{Case, unique_closest_by};
use swlsp_syntax::TextRange;

/// A terminal scalar is proof of the field's owner. An incomplete path or
/// a suffix inside JSON cannot establish a set of valid filter values.
pub(crate) enum PathCheck<'d> {
    Unknown(UnknownField),
    Scalar(&'d Definition, &'d Field),
}

impl PathCheck<'_> {
    pub fn is_sales_channel_field(&self, definitions: &[Definition]) -> bool {
        matches!(self, Self::Unknown(issue) if issue.is_sales_channel_field(definitions))
    }
}

pub(crate) struct UnknownField {
    pub entity: String,
    pub name: String,
    pub range: TextRange,
    pub association: bool,
    pub suggestion: Option<String>,
}

impl UnknownField {
    pub fn is_sales_channel_field(&self, definitions: &[Definition]) -> bool {
        definitions
            .iter()
            .any(|d| d.name == self.entity && d.sales_channel_fields.contains(&self.name))
    }
}

/// A field on a checked path that Shopware flags as deprecated.
pub(crate) struct DeprecatedField {
    pub entity: String,
    pub name: String,
    pub range: TextRange,
    pub association: bool,
    pub deprecation: Deprecation,
    /// The replacement, when it can take the place of the name in a filter.
    pub replacement: Option<String>,
}

fn identifier(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn runtime_property(name: &str) -> bool {
    matches!(
        name,
        "extensions" | "translated" | "customFields" | "apiAlias" | "_score"
    )
}

/// A PHP filter has no repository argument. Only a literal entity prefix
/// or a known association can establish the owner of the following segment.
pub(crate) fn check_unscoped<'d>(
    definitions: &'d [Definition],
    path: FieldPath<'_>,
    cancelled: impl Fn() -> bool,
    deprecated: &mut Vec<DeprecatedField>,
) -> Option<PathCheck<'d>> {
    let (head, suffix) = path.split_first()?;
    if !identifier(head) || runtime_property(head) {
        return None;
    }
    let owner = if definitions.iter().any(|d| d.name == head) {
        let candidate = swlsp_shopware_dal::unique_entity_definition(definitions, head)?;
        // Another entity may declare a scalar/JSON field or differently targeted
        // association with the same name as this entity.
        let conflicts = definitions.iter().any(|d| {
            d.fields.iter().any(|f| {
                f.name == head
                    && (!f.association
                        || swlsp_shopware_dal::association_target(definitions, f)
                            .is_none_or(|target| !std::ptr::eq(target, candidate)))
            })
        });
        if conflicts {
            return None;
        }
        candidate
    } else {
        path.unscoped_at(definitions, suffix.start.into(), cancelled)
            .step()?
            .definition
    };
    // PHP filters don't say whether the repository belongs to the sales
    // channel. A property declared by either definition is possible.
    walk_path(definitions, owner, suffix, false, false, deprecated)
        .filter(|issue| !issue.is_sales_channel_field(definitions))
}

/// When several definitions share the repository name, only a known
/// association can establish an unambiguous owner for the rest of the path.
pub(crate) fn check_criteria_path<'d>(
    definitions: &'d [Definition],
    root: &CriteriaRoot,
    path: FieldPath<'_>,
    associations_only: bool,
    deprecated: &mut Vec<DeprecatedField>,
) -> Option<PathCheck<'d>> {
    if let Some(definition) = unique_entity_definition(definitions, &root.entity) {
        let owner = follow_associations(definitions, definition, &root.associations)?;
        return walk_path(
            definitions,
            owner,
            path,
            root.associations.is_empty(),
            associations_only,
            deprecated,
        );
    }

    let (name, hops, suffix) = if let Some((first, rest)) = root.associations.split_first() {
        (first.as_str(), rest, path)
    } else {
        let (head, tail) = path.split_first()?;
        let (first, rest) = if head == root.entity {
            tail.split_first()?
        } else {
            (head, tail)
        };
        (first, &[][..], rest)
    };
    if !identifier(name) || runtime_property(name) {
        return None;
    }
    let mut target: Option<&Definition> = None;
    for field in entity_candidates(definitions, &root.entity)
        .into_iter()
        .flat_map(|d| d.fields.iter())
        .filter(|field| field.name == name)
    {
        // A scalar/JSON field, missing target or conflicting association
        // makes the suffix unsafe to diagnose.
        let next = if field.association && !field.target_entity.is_empty() {
            unique_entity_definition(definitions, &field.target_entity)?
        } else {
            association_target(definitions, field)?
        };
        if target.is_some_and(|previous| !std::ptr::eq(previous, next)) {
            return None;
        }
        target = Some(next);
    }
    let owner = follow_associations(definitions, target?, hops)?;
    walk_path(
        definitions,
        owner,
        suffix,
        false,
        associations_only,
        deprecated,
    )
}

/// Stop at the first missing segment. Everything after a value field can
/// be an arbitrary JSON key, and a missing association target proves nothing.
pub(crate) fn check_path<'d>(
    definitions: &'d [Definition],
    definition: &'d Definition,
    path: FieldPath<'_>,
    qualified: bool,
    associations_only: bool,
) -> Option<PathCheck<'d>> {
    walk_path(
        definitions,
        definition,
        path,
        qualified,
        associations_only,
        &mut Vec::new(),
    )
}

/// [`check_path`] that also collects the deprecated fields it passes.
pub(crate) fn walk_path<'d>(
    definitions: &'d [Definition],
    definition: &'d Definition,
    path: FieldPath<'_>,
    qualified: bool,
    associations_only: bool,
    deprecated: &mut Vec<DeprecatedField>,
) -> Option<PathCheck<'d>> {
    if !path.segments().all(|part| identifier(part.name)) {
        return None;
    }
    for step in path.walk(definitions, definition, qualified) {
        if step.entity_prefix {
            continue;
        }
        let definition = step.definition;
        let name = step.segment.name;
        let range = step.segment.range;
        // These are runtime containers or properties of serialized entities.
        if runtime_property(name) {
            return None;
        }
        let association = associations_only || step.segment.has_suffix;
        if let Some(field) = step.field {
            if let Some(deprecation) = &field.deprecated
                && (field.association || !associations_only)
            {
                deprecated.push(DeprecatedField {
                    entity: definition.name.clone(),
                    name: name.to_owned(),
                    range,
                    association: field.association,
                    deprecation: deprecation.as_ref().clone(),
                    replacement: (!step.segment.has_suffix)
                        .then(|| definition.equivalent_replacement(field))
                        .flatten()
                        .map(|other| other.name.clone()),
                });
            }
            if field.association {
                continue;
            }
            if !associations_only {
                return (!step.segment.has_suffix).then_some(PathCheck::Scalar(definition, field));
            }
        }
        let candidates = definition
            .fields
            .iter()
            .filter(|field| !association || field.association)
            .map(|field| field.name.as_str())
            .filter(|candidate| identifier(candidate));
        let suggestion = closest(name, candidates);
        return Some(PathCheck::Unknown(UnknownField {
            entity: definition.name.clone(),
            name: name.to_owned(),
            range,
            association,
            suggestion: suggestion.map(str::to_owned),
        }));
    }
    None
}

/// Short DAL and result names need a stricter edit budget.
pub(crate) fn closest<'a>(
    name: &str,
    candidates: impl Iterator<Item = &'a str>,
) -> Option<&'a str> {
    let limit = match name.len() {
        0..=2 => 0,
        3..=5 => 1,
        _ => 2,
    };
    unique_closest_by(name, candidates, Case::AsciiInsensitive, limit, |s| s)
}
