//! Shopware DAL entity definitions.
//!
//! [`Index`] persists entity definitions independently of the PHP semantic
//! index; [`context`] recognizes static DAL references in JavaScript, Twig
//! and PHP sources.

mod composed_name;
pub mod context;
mod criteria_scope;
mod deprecation;
mod extension;
mod field_path;
mod index;
pub mod request_criteria;
mod translation;
mod write;

pub use write::{CreateRequirement, WriteChoice, WriteOptions, WriteType, is_numeric_string};

pub use composed_name::ComposedName;
pub use context::*;
pub use criteria_scope::{
    BaseCriteria, JsCriteriaScopes, js_criteria_definition, js_criteria_members, js_criteria_root,
    js_criteria_root_with,
};
pub use deprecation::Deprecation;
pub use extension::DEFINITION_KIND_EXTENSION;
pub use field_path::CriteriaRoot as JsCriteriaRoot;
pub use field_path::{
    CriteriaRoot, FieldPath, FieldResolution, FieldSegment, FieldStep, unique_entity_definition,
};
pub use index::*;
pub use translation::unique_class_definition;

#[cfg(test)]
mod tests;
