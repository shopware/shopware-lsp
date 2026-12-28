//! Wire DTOs and command identifiers shared between the LSP scaffold/review
//! providers and the CLI/MCP client layer.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use swlsp_entityschema_model::{self as es, EntitySpec, FieldSpec};
use swlsp_lsp_protocol as protocol;

/// The client command of admin API service code actions: `(uri, className, method)`.
pub const GENERATE_API_SERVICE_ACTION: &str = "shopware.generateAdminApiService";
/// The server command that builds an admin API service edit.
pub const GENERATE_API_SERVICE_COMMAND: &str = "shopware/admin/api-service/generate";
/// Describes and generates Administration modules of a plugin.
pub const GENERATE_ADMIN_MODULE_COMMAND: &str = "shopware/admin/module/generate";

/// The server command that discovers extension points for a target.
pub const GET_EXTENSION_POINTS_COMMAND: &str = "shopware/extension-points/get";

/// The server command that tells what runs for a target, and in which order:
/// `{ "target": string }`.
pub const GET_RUN_ORDER_COMMAND: &str = "shopware/run-order/get";

/// The server command that creates Symfony scaffolds.
pub const CREATE_SYMFONY_SCAFFOLD_COMMAND: &str = "shopware/symfony/scaffold/create";
/// The server command that creates Shopware extension scaffolds.
pub const CREATE_SHOPWARE_SCAFFOLD_COMMAND: &str = "shopware/scaffold/create";

pub const ENTITY_SCHEMA_BOOTSTRAP_COMMAND: &str = "shopware/entity-schema/bootstrap";
pub const ENTITY_SCHEMA_SEARCH_COMMAND: &str = "shopware/entity-schema/search";
pub const ENTITY_SCHEMA_LOAD_COMMAND: &str = "shopware/entity-schema/load";
pub const ENTITY_SCHEMA_PREVIEW_COMMAND: &str = "shopware/entity-schema/preview";
pub const ENTITY_SCHEMA_APPLY_COMMAND: &str = "shopware/entity-schema/apply";
pub const ENTITY_SCHEMA_RECONCILE_COMMAND: &str = "shopware/entity-schema/reconcile";

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApiServiceRequest {
    /// The controller file.
    pub uri: String,
    /// The controller class; the first API controller of the file when empty.
    #[serde(rename = "className")]
    pub class_name: String,
    /// The PHP method of the one action to add to an existing service;
    /// every missing action when empty.
    pub method: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ApiServiceResponse {
    pub edit: Option<protocol::WorkspaceEdit>,
    #[serde(rename = "primaryFileUri")]
    pub primary_file_uri: String,
    /// Whether the service file is new.
    pub created: bool,
    /// The service methods the edit adds.
    pub methods: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdminModuleGenerateRequest {
    /// The plugin, or any directory in it.
    #[serde(rename = "directoryUri")]
    pub directory_uri: String,
    /// The entities that get a module when they have none.
    pub entities: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdminModuleGenerateResponse {
    /// `None` when every module is up to date.
    pub edit: Option<protocol::WorkspaceEdit>,
    /// The description of the modules.
    #[serde(rename = "primaryFileUri")]
    pub primary_file_uri: String,
    /// The names of every module the plugin describes.
    pub modules: Vec<String>,
    /// What the pages leave out although the entity has it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SymfonyScaffoldRequest {
    pub kind: String,
    #[serde(rename = "directoryUri")]
    pub directory_uri: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SymfonyScaffoldResponse {
    #[serde(rename = "fileUri")]
    pub file_uri: String,
    pub content: String,
    pub language: String,
    #[serde(rename = "className", skip_serializing_if = "String::is_empty")]
    pub class_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub namespace: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShopwareRequest {
    pub kind: String,
    #[serde(rename = "directoryUri")]
    pub directory_uri: String,
    pub name: String,
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub options: Map<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ShopwareResponse {
    pub edit: Option<protocol::WorkspaceEdit>,
    #[serde(rename = "primaryFileUri")]
    pub primary_file_uri: String,
    #[serde(
        rename = "shopwareVersion",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub shopware_version: String,
    /// What is left to do, or to know, about the generated files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EntitySchemaDocument {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<i32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EntitySchemaBootstrapRequest {
    #[serde(rename = "directoryUri")]
    pub directory_uri: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EntitySchemaGraph {
    pub snapshot_count: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub leaves: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub missing: BTreeMap<String, Vec<String>>,
    pub needs_reconciliation: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EntitySchemaFieldType {
    pub kind: String,
    pub label: String,
    pub stored: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub definition_kinds: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub requires_default_fields_override: bool,
    #[serde(rename = "id", skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template: Option<FieldSpec>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EntitySchemaBootstrapResponse {
    pub plugin: es::PluginContext,
    pub spec: EntitySpec,
    pub definition_kinds: Vec<String>,
    pub field_types: Vec<EntitySchemaFieldType>,
    pub graph: EntitySchemaGraph,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub existing: Vec<EntitySchemaRelationTarget>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub editable: Vec<EntitySchemaEditableTarget>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EntitySchemaEditableTarget {
    pub entity_name: String,
    pub definition_class: String,
    pub definition_kind: String,
    #[serde(rename = "fileUri")]
    pub file_uri: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EntitySchemaRelationTarget {
    pub entity_name: String,
    pub definition_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub definition_kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub entity_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub collection_class: String,
    #[serde(rename = "fileUri", skip_serializing_if = "String::is_empty")]
    pub file_uri: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<es::RelationTargetField>,
    #[serde(skip_serializing_if = "is_false")]
    pub version_aware: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub inheritance_aware: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EntitySchemaSearchRequest {
    pub query: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub limit: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EntitySchemaLoadRequest {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub definition_class: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub definition_kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub entity_name: String,
    #[serde(rename = "fileUri", skip_serializing_if = "String::is_empty")]
    pub file_uri: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub documents: BTreeMap<String, EntitySchemaDocument>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EntitySchemaPreviewRequest {
    pub spec: EntitySpec,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<es::Decision>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub drift_decision: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub documents: BTreeMap<String, EntitySchemaDocument>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EntitySchemaFilePreview {
    pub uri: String,
    pub action: String,
    pub language: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub before: String,
    pub after: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EntitySchemaPreviewResponse {
    pub revision: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<EntitySchemaFilePreview>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<es::ValidationIssue>,
    pub diff: es::SchemaDiff,
    pub destructive: bool,
    pub drift: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub drift_message: String,
    #[serde(rename = "snapshotId", skip_serializing_if = "String::is_empty")]
    pub snapshot_id: String,
    #[serde(rename = "primaryFileUri", skip_serializing_if = "String::is_empty")]
    pub primary_file_uri: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub migration_timestamp: i64,
    /// Definitions the previewed one refers to and nobody has written yet,
    /// each ready to preview once this one is applied.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub next_specs: Vec<EntitySpec>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EntitySchemaApplyRequest {
    #[serde(flatten)]
    pub preview: EntitySchemaPreviewRequest,
    pub revision: String,
    pub allow_destructive: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EntitySchemaApplyResponse {
    pub edit: Option<protocol::WorkspaceEdit>,
    #[serde(rename = "primaryFileUri")]
    pub primary_file_uri: String,
    #[serde(rename = "snapshotId")]
    pub snapshot_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EntitySchemaReconcileRequest {
    #[serde(rename = "directoryUri")]
    pub directory_uri: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub selected_leaf: String,
}
