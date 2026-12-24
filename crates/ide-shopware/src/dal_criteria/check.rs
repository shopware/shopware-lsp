//! Shared field-path validation for repository criteria in every language.
use swlsp_shopware_dal::{Definition, FieldPath};
use swlsp_suggestion::{Case, unique_closest_by};
use swlsp_syntax::TextRange;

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
pub(crate) fn check_unscoped(
    definitions: &[Definition],
    path: FieldPath<'_>,
    cancelled: impl Fn() -> bool,
) -> Option<UnknownField> {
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
    check_path(definitions, owner, suffix, false, false)
        .filter(|issue| !issue.is_sales_channel_field(definitions))
}

/// Stop at the first missing segment. Everything after a value field can
/// be an arbitrary JSON key, and a missing association target proves nothing.
pub(crate) fn check_path(
    definitions: &[Definition],
    definition: &Definition,
    path: FieldPath<'_>,
    qualified: bool,
    associations_only: bool,
) -> Option<UnknownField> {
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
            if field.association {
                continue;
            }
            if !associations_only {
                return None;
            }
        }
        let candidates = definition
            .fields
            .iter()
            .filter(|field| !association || field.association)
            .map(|field| field.name.as_str())
            .filter(|candidate| identifier(candidate));
        let suggestion = closest(name, candidates);
        return Some(UnknownField {
            entity: definition.name.clone(),
            name: name.to_owned(),
            range,
            association,
            suggestion: suggestion.map(str::to_owned),
        });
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
