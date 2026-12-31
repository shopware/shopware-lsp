//! Entity fields from the PHP definitions.
//!
//! The `EntitySchema` types of the Administration are generated and not
//! checked in, so most projects have none. The PHP entity definitions they
//! are generated from stand in for them.

use std::sync::{Arc, OnceLock};

use crate::*;

/// The type of `entity.extensions`: the fields other extensions add.
const EXTENSIONS_TYPE: &str = "EntityExtensions";

/// One field of an entity as the Administration sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EntityField {
    pub member: TwigVueMember,
    /// Added by an entity extension, so found under `extensions`.
    pub extension: bool,
    /// Also found under `translated`.
    pub translated: bool,
}

/// Looks up entity fields without a dependency on the PHP indexes.
pub trait EntitySchema: Send + Sync {
    /// Advanced whenever the fields of an entity may have changed.
    fn revision(&self) -> u64;
    /// The fields of `entity`; empty when it is unknown or ambiguous.
    fn fields(&self, entity: &str) -> IndexResult<Arc<[EntityField]>>;
}

/// The schema and the revision the effective components were built with.
#[derive(Default)]
pub(crate) struct EntitySchemaSource {
    schema: OnceLock<Arc<dyn EntitySchema>>,
    applied: std::sync::atomic::AtomicU64,
}

impl AdminComponentIndexer {
    /// Reads entity fields from `schema` where no generated types exist.
    pub fn set_entity_schema(&self, schema: Arc<dyn EntitySchema>) {
        if self.entity_schema.schema.set(schema).is_ok() {
            self.invalidate_template_component_cache();
        }
    }

    pub(crate) fn entity_schema_revision(&self) -> u64 {
        self.entity_schema
            .schema
            .get()
            .map_or(0, |schema| schema.revision())
    }

    /// Drops effective components whose member types were inferred from
    /// entity fields or Admin API routes that have changed since.
    pub(crate) fn follow_entity_schema(&self) {
        // Both only grow, so the sum changes with either of them.
        let revision = self.entity_schema_revision() + self.api_responses_revision();
        let applied = &self.entity_schema.applied;
        if applied.swap(revision, std::sync::atomic::Ordering::AcqRel) != revision {
            self.invalidate_template_component_cache();
        }
    }

    fn entity_fields(&self, entity: &str) -> IndexResult<Arc<[EntityField]>> {
        match self.entity_schema.schema.get() {
            Some(schema) => schema.fields(entity),
            None => Ok(Arc::default()),
        }
    }

    /// The members of `Entity<'name'>`; empty when the entity is unknown.
    pub(crate) fn schema_entity_members(&self, entity: &str) -> IndexResult<Vec<TwigVueMember>> {
        let fields = self.entity_fields(entity)?;
        if fields.is_empty() {
            return Ok(Vec::new());
        }
        let mut members: Vec<TwigVueMember> = fields
            .iter()
            .filter(|field| !field.extension)
            .map(|field| field.member.clone())
            .collect();
        let mut add = |name: &str, type_: String| {
            if !members.iter().any(|member| member.name == name) {
                members.push(TwigVueMember {
                    name: name.to_owned(),
                    type_,
                    ..Default::default()
                });
            }
        };
        let translated: Vec<String> = fields
            .iter()
            .filter(|field| field.translated && !field.extension)
            .map(|field| format!("'{}'", field.member.name))
            .collect();
        if !translated.is_empty() {
            add(
                "translated",
                format!("Pick<Entity<'{entity}'>, {}>", translated.join(" | ")),
            );
        }
        add(
            "extensions",
            if fields.iter().any(|field| field.extension) {
                format!("{EXTENSIONS_TYPE}<'{entity}'>")
            } else {
                "Record<string, unknown>".to_owned()
            },
        );
        Ok(members)
    }

    /// The shape of `EntityExtensions<'name'>`; `None` for any other type.
    pub(crate) fn entity_extensions_shape(
        &self,
        type_expression: &str,
        name: &str,
        arguments: &[String],
    ) -> Option<IndexResult<VueTypeShape>> {
        let entity = admin_named_string_generic(name, arguments, EXTENSIONS_TYPE)?;
        Some(self.entity_fields(&entity).map(|fields| {
            VueTypeShape {
                type_: type_expression.to_owned(),
                members: fields
                    .iter()
                    .filter(|field| field.extension)
                    .map(|field| field.member.clone())
                    .collect(),
                // PHP code can add extensions no definition declares.
                complete: false,
            }
        }))
    }
}

/// The entity name in a string literal, as an expression or as a type. Unions
/// (`'a' | 'b'`) and template strings with placeholders name no entity.
pub(crate) fn entity_name_literal(literal: &str) -> Option<String> {
    let name = admin_type_string_literal(literal);
    let valid = !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    valid.then_some(name)
}
