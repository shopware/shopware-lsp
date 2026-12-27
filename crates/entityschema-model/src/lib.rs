//! Pure Shopware DAL entity schema model, canonical JSON encoding, and wire
//! DTOs.
//!
//! Kept free of parser, PHP, and store dependencies so protocol and CLI/MCP
//! crates can serialize entity-designer specs and diffs without waiting on the
//! full PHP/entityschema analysis stack.

pub mod canonical_json;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::canonical_json::{
    integral_f64, integral_opt_f64, is_false, is_zero_f64, is_zero_i64, null_if_empty, nullable,
};

pub type FieldKind = String;
pub type DefinitionKind = String;
pub type DeleteBehavior = String;
pub type IndexKind = String;
pub type FieldFlagKind = String;

pub const DEFINITION_ENTITY: &str = "entity";
pub const DEFINITION_MAPPING: &str = "mapping";
pub const DEFINITION_EXTENSION: &str = "extension";
pub const DEFINITION_BULK_EXTENSION: &str = "bulk-extension";

pub const FIELD_ID: &str = "id";
pub const FIELD_BINARY_ID: &str = "binary-id";
pub const FIELD_STRING: &str = "string";
pub const FIELD_ENUM: &str = "enum";
pub const FIELD_LONG_TEXT: &str = "long-text";
pub const FIELD_INT: &str = "int";
pub const FIELD_FLOAT: &str = "float";
pub const FIELD_BOOL: &str = "bool";
pub const FIELD_DATE: &str = "date";
pub const FIELD_DATE_TIME: &str = "datetime";
pub const FIELD_JSON: &str = "json";
pub const FIELD_LIST: &str = "list";
pub const FIELD_OBJECT: &str = "object";
pub const FIELD_BLOB: &str = "blob";
pub const FIELD_AUTO_INCREMENT: &str = "auto-increment";
pub const FIELD_CREATED_AT: &str = "created-at";
pub const FIELD_UPDATED_AT: &str = "updated-at";
pub const FIELD_VERSION: &str = "version";
pub const FIELD_REFERENCE_VERSION: &str = "reference-version";
pub const FIELD_FOREIGN_KEY: &str = "foreign-key";
pub const FIELD_MANY_TO_ONE: &str = "many-to-one";
pub const FIELD_ONE_TO_ONE: &str = "one-to-one";
pub const FIELD_ONE_TO_MANY: &str = "one-to-many";
pub const FIELD_MANY_TO_MANY: &str = "many-to-many";
pub const FIELD_HIERARCHY: &str = "hierarchy";
pub const FIELD_LOCKED: &str = "locked";

pub const DELETE_RESTRICT: &str = "restrict";
pub const DELETE_CASCADE: &str = "cascade";
pub const DELETE_SET_NULL: &str = "set-null";

pub const INDEX_NORMAL: &str = "index";
pub const INDEX_UNIQUE: &str = "unique";

pub const FLAG_REQUIRED: &str = "required";
pub const FLAG_PRIMARY_KEY: &str = "primary-key";
pub const FLAG_API_AWARE: &str = "api-aware";
pub const FLAG_SEARCH_RANKING: &str = "search-ranking";
pub const FLAG_CASCADE_DELETE: &str = "cascade-delete";
pub const FLAG_SET_NULL_ON_DELETE: &str = "set-null-on-delete";
pub const FLAG_RESTRICT_DELETE: &str = "restrict-delete";
pub const FLAG_RUNTIME: &str = "runtime";
pub const FLAG_COMPUTED: &str = "computed";
pub const FLAG_NO_CONSTRAINT: &str = "no-constraint";
pub const FLAG_INHERITED: &str = "inherited";
pub const FLAG_REVERSE_INHERITED: &str = "reverse-inherited";
pub const FLAG_WRITE_PROTECTED: &str = "write-protected";
pub const FLAG_ALLOW_HTML: &str = "allow-html";
pub const FLAG_ALLOW_EMPTY_STRING: &str = "allow-empty-string";
pub const FLAG_AS_ARRAY: &str = "as-array";
pub const FLAG_IMMUTABLE: &str = "immutable";
pub const FLAG_SINCE: &str = "since";
pub const FLAG_DEPRECATED: &str = "deprecated";
pub const FLAG_IGNORE_IN_OPEN_API_SCHEMA: &str = "ignore-in-openapi-schema";
pub const FLAG_IGNORE_IN_UNUSED_MEDIA_SEARCH: &str = "ignore-in-unused-media-search";
pub const FLAG_API_CRITERIA_AWARE: &str = "api-criteria-aware";
pub const FLAG_RULE_AREAS: &str = "rule-areas";
pub const FLAG_CHOICE: &str = "choice";
pub const FLAG_DO_NOT_USE_CONTEXT: &str = "do-not-use-context";
pub const FLAG_EXTENSION: &str = "extension";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BulkExtensionTargetSpec {
    pub id: String,
    pub entity_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub extended_definition_class: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extended_fields: Vec<RelationTargetField>,
    #[serde(deserialize_with = "nullable", serialize_with = "null_if_empty")]
    pub fields: Vec<FieldSpec>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub indexes: Vec<IndexSpec>,
}

/// DAL flags which change how a field participates in persistence.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FieldBehavior {
    #[serde(skip_serializing_if = "is_false")]
    pub runtime: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runtime_dependencies: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub runtime_dependencies_expression: String,
    #[serde(skip_serializing_if = "is_false")]
    pub computed: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub no_constraint: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FieldImplementation {
    pub class: String,
    pub constructor_mode: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub additional_arguments: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fixed_arguments: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fixed_storage_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fixed_property_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub entity_type: String,
    #[serde(skip_serializing_if = "is_false")]
    pub entity_boolean_getter: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub entity_trait: String,
    #[serde(skip_serializing_if = "is_false")]
    pub manage_entity: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub implicit_computed: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub max_length_argument: bool,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub minimum_additional_arguments: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ConditionalAssociation {
    pub condition_expression: String,
    pub alternative_kind: FieldKind,
    #[serde(skip_serializing_if = "is_false")]
    pub alternative_autoload: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FieldMetadata {
    #[serde(rename = "allowHtmlSanitized", skip_serializing_if = "Option::is_none")]
    pub allow_html: Option<bool>,
    #[serde(skip_serializing_if = "is_false")]
    pub allow_empty_string: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub as_array: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub immutable: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub since: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deprecated: Option<Deprecation>,
    #[serde(rename = "ignoreInOpenapiSchema", skip_serializing_if = "is_false")]
    pub ignore_in_open_api_schema: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub ignore_in_unused_media_search: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub api_criteria_aware: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rule_areas: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choice: Option<ChoiceSpec>,
    #[serde(skip_serializing_if = "is_false")]
    pub do_not_use_context: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub extension: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Deprecation {
    pub deprecated_since: String,
    pub will_be_removed_in: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub replaced_by: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChoiceSpec {
    #[serde(deserialize_with = "nullable", serialize_with = "null_if_empty")]
    pub values: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strict: Option<bool>,
}

/// A serializable representation of every DAL flag the class-based field
/// model understands. Only arguments belonging to `kind` are valid.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FieldFlagSpec {
    pub kind: FieldFlagKind,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub api_sources: Vec<String>,
    #[serde(skip_serializing_if = "is_zero_f64", serialize_with = "integral_f64")]
    pub search_ranking: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_tokenize: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runtime_dependencies: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub runtime_dependencies_expression: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub inherited_foreign_key: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reverse_property: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub write_scopes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_html_sanitized: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clone_relevant: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enforced_by_constraint: Option<bool>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub since: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deprecated: Option<Deprecation>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rule_areas: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choice: Option<ChoiceSpec>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FieldModificationSpec {
    pub id: String,
    pub property_name: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub add_flags: Vec<FieldFlagSpec>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remove_flags: Vec<FieldFlagKind>,
}

/// The editable designer representation of one field. Relation rows are
/// logical: a many-to-one row renders both an FkField and its association.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FieldSpec {
    pub id: String,
    pub kind: FieldKind,
    pub property_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub foreign_key_property_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub storage_name: String,
    #[serde(skip_serializing_if = "is_false")]
    pub required: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub primary: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub api_aware: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub api_aware_sources: Vec<String>,
    #[serde(skip_serializing_if = "is_zero_f64", serialize_with = "integral_f64")]
    pub search_ranking: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_ranking_tokenize: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub behavior: Option<FieldBehavior>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub implementation: Option<FieldImplementation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<FieldMetadata>,
    #[serde(skip_serializing_if = "is_false")]
    pub write_protected: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub write_protected_scopes: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub inherited: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub inherited_foreign_key: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub preserved_flags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub modifiers_before_flags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub modifiers_after_flags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub association_flags: Vec<String>,
    #[serde(
        rename = "associationModifiersBeforeFlags",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub association_before_flags: Vec<String>,
    #[serde(
        rename = "associationModifiersAfterFlags",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub association_after_flags: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub association_api_aware: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub association_api_aware_sources: Vec<String>,
    #[serde(
        rename = "associationSearchRanking",
        skip_serializing_if = "is_zero_f64",
        serialize_with = "integral_f64"
    )]
    pub association_search_rank: f64,
    #[serde(
        rename = "associationSearchRankingTokenize",
        skip_serializing_if = "Option::is_none"
    )]
    pub association_search_tokenize: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub association_behavior: Option<FieldBehavior>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub association_metadata: Option<FieldMetadata>,
    #[serde(skip_serializing_if = "is_false")]
    pub association_autoload: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conditional_association: Option<ConditionalAssociation>,
    #[serde(skip_serializing_if = "is_false")]
    pub association_write_protected: bool,
    #[serde(
        rename = "associationWriteProtectedScopes",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub association_write_scopes: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub association_inherited: bool,
    #[serde(
        rename = "associationInheritedForeignKey",
        skip_serializing_if = "String::is_empty"
    )]
    pub association_inherited_fk: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reverse_inherited_property: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub hierarchy_parent_property: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hierarchy_children_flags: Vec<String>,
    #[serde(
        rename = "hierarchyChildrenModifiersBeforeFlags",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub hierarchy_children_before: Vec<String>,
    #[serde(
        rename = "hierarchyChildrenModifiersAfterFlags",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub hierarchy_children_after: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub hierarchy_children_api_aware: bool,
    #[serde(
        rename = "hierarchyChildrenApiAwareSources",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub hierarchy_children_api_sources: Vec<String>,
    #[serde(
        rename = "hierarchyChildrenSearchRanking",
        skip_serializing_if = "is_zero_f64",
        serialize_with = "integral_f64"
    )]
    pub hierarchy_children_rank: f64,
    #[serde(
        rename = "hierarchyChildrenSearchRankingTokenize",
        skip_serializing_if = "Option::is_none"
    )]
    pub hierarchy_children_tokenize: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hierarchy_children_behavior: Option<FieldBehavior>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hierarchy_children_metadata: Option<FieldMetadata>,
    #[serde(
        rename = "hierarchyChildrenWriteProtected",
        skip_serializing_if = "is_false"
    )]
    pub hierarchy_children_protected: bool,
    #[serde(
        rename = "hierarchyChildrenWriteProtectedScopes",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub hierarchy_children_write_scopes: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub hierarchy_children_inherited: bool,
    #[serde(
        rename = "hierarchyChildrenInheritedForeignKey",
        skip_serializing_if = "String::is_empty"
    )]
    pub hierarchy_children_inherited_fk: String,
    #[serde(
        rename = "hierarchyChildrenReverseInheritedProperty",
        skip_serializing_if = "String::is_empty"
    )]
    pub hierarchy_children_reverse: String,
    #[serde(skip_serializing_if = "is_false")]
    pub hierarchy_version_aware: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub hierarchy_version_api_aware: bool,
    #[serde(
        rename = "hierarchyVersionApiAwareSources",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub hierarchy_version_api_sources: Vec<String>,
    #[serde(
        rename = "hierarchyVersionWriteProtected",
        skip_serializing_if = "is_false"
    )]
    pub hierarchy_version_protected: bool,
    #[serde(
        rename = "hierarchyVersionWriteProtectedScopes",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub hierarchy_version_write_scopes: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub hierarchy_version_inherited: bool,
    #[serde(
        rename = "hierarchyVersionInheritedForeignKey",
        skip_serializing_if = "String::is_empty"
    )]
    pub hierarchy_version_inherited_fk: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hierarchy_version_flags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hierarchy_version_behavior: Option<FieldBehavior>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hierarchy_version_metadata: Option<FieldMetadata>,
    #[serde(
        rename = "hierarchyVersionModifiersBeforeFlags",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub hierarchy_version_before: Vec<String>,
    #[serde(
        rename = "hierarchyVersionModifiersAfterFlags",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub hierarchy_version_after: Vec<String>,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub max_length: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub element_type_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub json_property_mapping_expression: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub json_default_expression: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub enum_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub enum_case: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub enum_backing_type: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub target_definition_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub target_entity_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub target_collection_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub target_entity_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reference_field: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reference_storage_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mapping_definition_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mapping_local_column: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mapping_reference_column: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source_column: String,
    #[serde(skip_serializing_if = "is_false")]
    pub uses_existing_column: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub delete_behavior: DeleteBehavior,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delete_clone_relevant: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delete_enforced_by_constraint: Option<bool>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub migration_default: String,
    #[serde(skip_serializing_if = "is_false")]
    pub translated: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub translation_definition_only: bool,
    #[serde(rename = "translationUseForSorting", skip_serializing_if = "is_false")]
    pub translation_use_for_sort: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translation_api_aware: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub translation_api_aware_sources: Vec<String>,
    #[serde(
        rename = "translationSearchRanking",
        skip_serializing_if = "Option::is_none",
        serialize_with = "integral_opt_f64"
    )]
    pub translation_search_rank: Option<f64>,
    #[serde(
        rename = "translationSearchRankingTokenize",
        skip_serializing_if = "Option::is_none"
    )]
    pub translation_search_tokenize: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translation_behavior: Option<FieldBehavior>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translation_metadata: Option<FieldMetadata>,
    #[serde(skip_serializing_if = "is_false")]
    pub translation_write_protected: bool,
    #[serde(
        rename = "translationWriteProtectedScopes",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub translation_write_scopes: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub translation_inherited: bool,
    #[serde(
        rename = "translationInheritedForeignKey",
        skip_serializing_if = "String::is_empty"
    )]
    pub translation_inherited_fk: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub translation_flags: Vec<String>,
    #[serde(
        rename = "translationModifiersBeforeFlags",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub translation_before_flags: Vec<String>,
    #[serde(
        rename = "translationModifiersAfterFlags",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub translation_after_flags: Vec<String>,
    pub editable: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub raw: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct IndexSpec {
    pub name: String,
    pub kind: IndexKind,
    #[serde(deserialize_with = "nullable", serialize_with = "null_if_empty")]
    pub columns: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub translation: bool,
}

/// The companion DAL translation bundle owned by a parent entity.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TranslationSpec {
    pub enabled: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub entity_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub definition_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub entity_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub collection_class: String,
    #[serde(rename = "definitionUri", skip_serializing_if = "String::is_empty")]
    pub definition_uri: String,
    #[serde(rename = "entityUri", skip_serializing_if = "String::is_empty")]
    pub entity_uri: String,
    #[serde(rename = "collectionUri", skip_serializing_if = "String::is_empty")]
    pub collection_uri: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub parent_definition_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub parent_storage_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub parent_property_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub association_property: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub association_local_field: String,
    #[serde(skip_serializing_if = "is_false")]
    pub association_required: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub association_api_aware: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub association_api_aware_sources: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub association_behavior: Option<FieldBehavior>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub association_metadata: Option<FieldMetadata>,
    #[serde(skip_serializing_if = "is_false")]
    pub association_write_protected: bool,
    #[serde(
        rename = "associationWriteProtectedScopes",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub association_write_scopes: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub association_inherited: bool,
    #[serde(
        rename = "associationInheritedForeignKey",
        skip_serializing_if = "String::is_empty"
    )]
    pub association_inherited_fk: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reverse_inherited_property: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub association_flags: Vec<String>,
    #[serde(
        rename = "associationModifiersBeforeFlags",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub association_before_flags: Vec<String>,
    #[serde(
        rename = "associationModifiersAfterFlags",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub association_after_flags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub definition_behavior: Option<DefinitionBehaviorSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub definition_metadata: Option<DefinitionMetadataSpec>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DefinitionDefaultSpec {
    pub property_name: String,
    pub value_expression: String,
}

/// Common class-based EntityDefinition hooks that are safe to author
/// structurally. Arbitrary method bodies stay immutable raw methods.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DefinitionMetadataSpec {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub since: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub defaults: Vec<DefinitionDefaultSpec>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub child_defaults: Vec<DefinitionDefaultSpec>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub hydrator_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub since_method_raw: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub defaults_method_raw: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub child_defaults_method_raw: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub hydrator_method_raw: String,
}

/// Class-level EntityDefinition behavior not expressed by defineFields.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DefinitionBehaviorSpec {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub parent_definition_class: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_aware: Option<bool>,
    #[serde(skip_serializing_if = "is_false")]
    pub override_default_fields: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub default_fields: Vec<FieldSpec>,
    #[serde(skip_serializing_if = "is_false")]
    pub override_base_fields: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub base_fields: Vec<FieldSpec>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub restrict_delete_meta_properties: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub parent_definition_method_raw: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version_aware_method_raw: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub inheritance_aware_method_raw: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub default_fields_method_raw: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub base_fields_method_raw: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub restrict_delete_meta_method_raw: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EntitySpec {
    pub mode: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub definition_kind: DefinitionKind,
    #[serde(rename = "pluginRootUri")]
    pub plugin_root_uri: String,
    #[serde(rename = "directoryUri")]
    pub directory_uri: String,
    pub namespace: String,
    pub class_name: String,
    pub entity_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub extended_definition_class: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extended_fields: Vec<RelationTargetField>,
    #[serde(skip_serializing_if = "is_false")]
    pub inheritance_aware: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub definition_behavior: Option<DefinitionBehaviorSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub definition_metadata: Option<DefinitionMetadataSpec>,
    #[serde(skip_serializing_if = "is_false")]
    pub read_protected: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub read_protection_scopes: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub write_protected: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub write_protection_scopes: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub preserved_protections: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub protection_method_raw: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub field_modifications: Vec<FieldModificationSpec>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub modify_fields_method_raw: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub collect_method_raw: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bulk_extensions: Vec<BulkExtensionTargetSpec>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub shopware_version: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub definition_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub entity_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub collection_class: String,
    #[serde(rename = "definitionUri", skip_serializing_if = "String::is_empty")]
    pub definition_uri: String,
    #[serde(rename = "entityUri", skip_serializing_if = "String::is_empty")]
    pub entity_uri: String,
    #[serde(rename = "collectionUri", skip_serializing_if = "String::is_empty")]
    pub collection_uri: String,
    #[serde(deserialize_with = "nullable")]
    pub fields: Vec<FieldSpec>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub indexes: Vec<IndexSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translation: Option<TranslationSpec>,
    #[serde(rename = "serviceUri", skip_serializing_if = "String::is_empty")]
    pub service_uri: String,
    pub create_migration: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub migration_name: String,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub migration_timestamp: i64,
    #[serde(rename = "baseSnapshotIds", skip_serializing_if = "Vec::is_empty")]
    pub base_snapshot_ids: Vec<String>,
}

/// The committed database-facing representation. Entity keys are technical
/// entity/table names and column keys are physical storage names.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Schema {
    #[serde(deserialize_with = "nullable")]
    pub entities: BTreeMap<String, Entity>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Entity {
    pub name: String,
    #[serde(skip_serializing_if = "is_false")]
    pub external: bool,
    #[serde(deserialize_with = "nullable")]
    pub columns: BTreeMap<String, Column>,
    #[serde(deserialize_with = "nullable")]
    pub indexes: BTreeMap<String, Index>,
    #[serde(deserialize_with = "nullable")]
    pub foreign_keys: BTreeMap<String, ForeignKey>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Column {
    pub name: String,
    pub sql_type: String,
    pub not_null: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub primary_key: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub auto_increment: bool,
    #[serde(skip)]
    pub backfill_sql: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Index {
    pub name: String,
    pub unique: bool,
    #[serde(deserialize_with = "nullable", serialize_with = "null_if_empty")]
    pub columns: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ForeignKey {
    pub name: String,
    pub column: String,
    pub reference_entity: String,
    pub reference_column: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reference_columns: Vec<String>,
    pub on_delete: DeleteBehavior,
    pub on_update: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RelationTarget {
    pub definition_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub definition_kind: DefinitionKind,
    pub entity_class: String,
    pub collection_class: String,
    pub entity_name: String,
    #[serde(rename = "fileUri", skip_serializing_if = "String::is_empty")]
    pub file_uri: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<RelationTargetField>,
    #[serde(skip_serializing_if = "is_false")]
    pub version_aware: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub inheritance_aware: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RelationTargetField {
    pub property_name: String,
    pub storage_name: String,
    #[serde(skip_serializing_if = "is_false")]
    pub primary: bool,
}

/// Resolves either a fully-qualified definition class or a technical entity
/// name. Entity-name resolution serves Shopware 6.7+ EntityExtensions whose
/// only mandatory target method is `getEntityName()`.
pub type RelationLookup<'a> = &'a dyn Fn(&str) -> Option<RelationTarget>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportedTranslation {
    pub spec: TranslationSpec,
    pub fields: Vec<FieldSpec>,
}

impl Schema {
    /// The schema in its comparable form; schemas are already normalized
    /// on construction, so this is an owned copy.
    pub fn normalize(&self) -> Schema {
        self.clone()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PluginContext {
    #[serde(skip)]
    pub root: String,
    #[serde(rename = "rootUri")]
    pub root_uri: String,
    pub composer_name: String,
    pub plugin_class: String,
    #[serde(skip)]
    pub source_root: String,
    #[serde(rename = "sourceRootUri")]
    pub source_root_uri: String,
    pub base_namespace: String,
    pub namespace: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub shopware_version: String,
    #[serde(rename = "serviceUris", skip_serializing_if = "Vec::is_empty")]
    pub service_uris: Vec<String>,
    #[serde(skip)]
    pub snapshot_directory: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PluginIdentity {
    pub composer_name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MigrationReference {
    pub path: String,
    pub timestamp: i64,
    #[serde(rename = "sha256")]
    pub sha256: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Decision {
    pub kind: String,
    pub entity: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub from: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub to: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ValidationIssue {
    pub code: String,
    pub message: String,
    #[serde(rename = "fieldId", skip_serializing_if = "String::is_empty")]
    pub field_id: String,
    pub severity: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColumnChange {
    pub entity: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Column>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<Column>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RenameCandidate {
    pub from: String,
    pub score: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RenameQuestion {
    pub entity: String,
    pub added: String,
    #[serde(
        deserialize_with = "crate::canonical_json::nullable",
        serialize_with = "crate::canonical_json::null_if_empty"
    )]
    pub candidates: Vec<RenameCandidate>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EntityRenameQuestion {
    pub added: String,
    #[serde(
        deserialize_with = "crate::canonical_json::nullable",
        serialize_with = "crate::canonical_json::null_if_empty"
    )]
    pub candidates: Vec<RenameCandidate>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SchemaDiff {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub created_entities: Vec<Entity>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_entities: Vec<Entity>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub added_columns: Vec<ColumnChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_columns: Vec<ColumnChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changed_columns: Vec<ColumnChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rename_questions: Vec<RenameQuestion>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub added_indexes: Vec<IndexChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_indexes: Vec<IndexChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub added_foreign_keys: Vec<ForeignKeyChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_foreign_keys: Vec<ForeignKeyChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changed_primary_keys: Vec<PrimaryKeyChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub entity_rename_questions: Vec<EntityRenameQuestion>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IndexChange {
    pub entity: String,
    pub index: Index,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ForeignKeyChange {
    pub entity: String,
    pub foreign_key: ForeignKey,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrimaryKeyChange {
    pub entity: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
}

impl SchemaDiff {
    pub fn destructive(&self) -> bool {
        !self.removed_entities.is_empty()
            || !self.removed_columns.is_empty()
            || !self.removed_indexes.is_empty()
            || !self.removed_foreign_keys.is_empty()
            || !self.changed_columns.is_empty()
            || !self.changed_primary_keys.is_empty()
    }

    pub fn database_changed(&self) -> bool {
        !self.created_entities.is_empty()
            || !self.removed_entities.is_empty()
            || !self.entity_rename_questions.is_empty()
            || !self.added_columns.is_empty()
            || !self.removed_columns.is_empty()
            || !self.changed_columns.is_empty()
            || !self.added_indexes.is_empty()
            || !self.removed_indexes.is_empty()
            || !self.added_foreign_keys.is_empty()
            || !self.removed_foreign_keys.is_empty()
            || !self.changed_primary_keys.is_empty()
    }
}
