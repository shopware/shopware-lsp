//! The order the entities of a call are written in.

use std::collections::BTreeSet;

use swlsp_cli_core::CliError;
use swlsp_entityschema_model::{self as es, EntitySpec, FieldSpec};

use super::Step;

pub(super) fn holds_foreign_key(field: &FieldSpec) -> bool {
    matches!(
        field.kind.as_str(),
        es::FIELD_MANY_TO_ONE | es::FIELD_ONE_TO_ONE | es::FIELD_FOREIGN_KEY
    )
}

fn targets(field: &FieldSpec, spec: &EntitySpec) -> bool {
    if field.target_entity_name.is_empty() {
        !spec.class_name.is_empty()
            && field.target_definition_class.rsplit('\\').next()
                == Some(format!("{}Definition", spec.class_name).as_str())
    } else {
        field.target_entity_name == spec.entity_name
    }
}

/// Orders the entities so that a foreign key follows the table it points to.
/// Fields whose target is created later are added afterwards.
/// `changed` are the entities the same call changes: a foreign key to one of
/// them can be written at once, but an association may need its new columns.
pub(super) fn plan(
    mut waiting: Vec<EntitySpec>,
    changed: &BTreeSet<String>,
) -> (Vec<Step>, Vec<Step>) {
    let mut steps = Vec::new();
    let mut associations = Vec::new();
    while !waiting.is_empty() {
        let blocks = |index: usize, field: &FieldSpec| {
            holds_foreign_key(field)
                && waiting
                    .iter()
                    .enumerate()
                    .any(|(other, spec)| other != index && targets(field, spec))
        };
        // Foreign keys that form a circle: start where the key is optional.
        let next = (0..waiting.len())
            .min_by_key(|&index| {
                waiting[index]
                    .fields
                    .iter()
                    .filter(|field| blocks(index, field))
                    .map(|field| if field.required { 2 } else { 1 })
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        let mut spec = waiting.remove(next);
        let (later, now) = std::mem::take(&mut spec.fields)
            .into_iter()
            .partition::<Vec<_>, _>(|field| {
                waiting.iter().any(|other| targets(field, other))
                    || !holds_foreign_key(field) && changed.contains(&field.target_entity_name)
            });
        spec.fields = now;
        if !later.is_empty() {
            associations.push(Step::Associate {
                entity_name: spec.entity_name.clone(),
                fields: later,
            });
        }
        steps.push(Step::Create(Box::new(spec)));
    }
    (steps, associations)
}

/// A foreign key added to an existing table cannot be required.
pub(super) fn check_circles(steps: &[Step]) -> Result<(), CliError> {
    for step in steps {
        if let Step::Associate {
            entity_name,
            fields,
        } = step
            && let Some(field) = fields
                .iter()
                .find(|field| field.required && holds_foreign_key(field))
        {
            return Err(CliError::fail(format!(
                "{entity_name} and {} require each other, so neither can be written first; make {entity_name}.{} or the field that leads back optional",
                field.target_entity_name, field.property_name
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entity(name: &str, fields: &[(&str, &str, bool)]) -> EntitySpec {
        EntitySpec {
            entity_name: name.into(),
            fields: fields
                .iter()
                .map(|(kind, target, required)| FieldSpec {
                    kind: (*kind).into(),
                    target_entity_name: (*target).into(),
                    required: *required,
                    ..FieldSpec::default()
                })
                .collect(),
            ..EntitySpec::default()
        }
    }

    /// The steps as `entity(kind target, …)`; `+` adds to an entity.
    fn describe(entities: Vec<EntitySpec>) -> Vec<String> {
        let list = |fields: &[FieldSpec]| {
            fields
                .iter()
                .map(|field| format!("{} {}", field.kind, field.target_entity_name))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let (steps, associations) = plan(entities, &BTreeSet::new());
        steps
            .iter()
            .chain(&associations)
            .map(|step| match step {
                Step::Create(spec) => format!("{}({})", spec.entity_name, list(&spec.fields)),
                Step::Associate {
                    entity_name,
                    fields,
                } => format!("+{entity_name}({})", list(fields)),
                Step::Change { .. } | Step::Extend { .. } => unreachable!("not planned here"),
            })
            .collect()
    }

    #[test]
    fn tables_precede_the_foreign_keys_to_them() {
        assert_eq!(
            describe(vec![
                entity("comment", &[("many-to-one", "post", true)]),
                entity(
                    "post",
                    &[
                        ("one-to-many", "comment", false),
                        ("many-to-one", "author", true),
                        ("many-to-many", "product", false),
                    ],
                ),
                entity("author", &[("many-to-one", "media", false)]),
            ]),
            [
                "author(many-to-one media)",
                "post(many-to-one author, many-to-many product)",
                "comment(many-to-one post)",
                "+post(one-to-many comment)",
            ]
        );
    }

    #[test]
    fn a_circle_of_foreign_keys_opens_at_the_optional_one() {
        assert_eq!(
            describe(vec![
                entity("post", &[("many-to-one", "revision", true)]),
                entity(
                    "revision",
                    &[
                        ("many-to-one", "post", false),
                        ("many-to-one", "revision", false)
                    ],
                ),
            ]),
            [
                "revision(many-to-one revision)",
                "post(many-to-one revision)",
                "+revision(many-to-one post)",
            ]
        );
    }

    #[test]
    fn a_circle_of_required_foreign_keys_is_refused() {
        let steps = plan(
            vec![
                entity("post", &[("many-to-one", "revision", true)]),
                entity("revision", &[("many-to-one", "post", true)]),
            ],
            &BTreeSet::new(),
        );
        let error = check_circles(&steps.1).unwrap_err().message;
        assert!(
            error.contains("post and revision require each other"),
            "{error}"
        );
        assert!(
            check_circles(
                &plan(
                    vec![entity("post", &[("many-to-one", "post", true)])],
                    &BTreeSet::new()
                )
                .1
            )
            .is_ok()
        );
    }
}
