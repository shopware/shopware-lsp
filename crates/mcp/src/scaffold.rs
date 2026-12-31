//! Scaffold and entity-schema tools. Generators run
//! through the production LSP commands; their workspace edits are validated
//! against the root and previewed (or written when requested).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use swlsp_entityschema_model::{self as es, EntitySpec, FieldSpec};
use swlsp_lsp_protocol::{
    CREATE_FILE_OPERATION, DocumentChange, OptionalVersionedTextDocumentIdentifier, Range,
    TextEdit, WorkspaceEdit,
};
use swlsp_scaffold_protocol::{
    self as scaffold, AdminModuleGenerateRequest, AdminModuleGenerateResponse, ApiServiceRequest,
    ApiServiceResponse, EntitySchemaApplyResponse, EntitySchemaBootstrapRequest,
    EntitySchemaBootstrapResponse, EntitySchemaFieldType, EntitySchemaPreviewRequest,
    EntitySchemaReconcileRequest, GENERATE_ADMIN_MODULE_COMMAND, GENERATE_API_SERVICE_COMMAND,
};

use super::tools::{bounded_limit, decode};
use super::{McpRuntime, ToolCall, entity_batch, output};
use swlsp_cli_core::CliError;
use swlsp_cli_core::edit::{EditMode, apply_workspace_edit};
use swlsp_cli_core::session::CliSession;

pub(crate) fn dispatch(
    runtime: &ToolCall<'_>,
    name: &str,
    arguments: Value,
) -> Result<Value, CliError> {
    match name {
        "shopware_scaffold_catalog" => output(&ScaffoldCatalogOutput {
            protocol_version: swlsp_integration::PROTOCOL_VERSION,
            scaffolds: swlsp_integration::scaffolds(),
            entity_schema: true,
        }),
        "shopware_scaffold" => output(&scaffold_tool(runtime, decode(arguments)?)?),
        "shopware_admin_api_service" => output(&api_service(runtime, decode(arguments)?)?),
        "shopware_admin_module" => output(&admin_module(runtime, decode(arguments)?)?),
        "shopware_entity_schema_field_types" => output(&field_types(runtime, decode(arguments)?)?),
        "shopware_entity_schema_write" => {
            output(&entity_batch::write(runtime, decode(arguments)?)?)
        }
        "shopware_entity_schema_reconcile" => output(&reconcile(runtime, decode(arguments)?)?),
        _ => Err(CliError::fail(format!("unknown tool {name}"))),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ScaffoldCatalogOutput {
    protocol_version: i32,
    scaffolds: Vec<swlsp_integration::ScaffoldDefinition>,
    entity_schema: bool,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ScaffoldInput {
    family: String,
    kind: String,
    directory: String,
    name: String,
    options: Map<String, Value>,
    write: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ScaffoldOutput {
    family: String,
    kind: String,
    applied: bool,
    primary_file: String,
    files: Vec<String>,
    diff: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    shopware_version: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    notes: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct ApiServiceInput {
    path: String,
    class_name: String,
    method: String,
    write: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ApiServiceOutput {
    applied: bool,
    created: bool,
    primary_file: String,
    methods: Vec<String>,
    files: Vec<String>,
    diff: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AdminModuleInput {
    directory: String,
    entities: Vec<String>,
    write: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AdminModuleOutput {
    applied: bool,
    description: String,
    modules: Vec<String>,
    files: Vec<String>,
    diff: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    notes: Vec<String>,
    /// How to write the description, when the call added to it.
    #[serde(skip_serializing_if = "str::is_empty")]
    format: &'static str,
    next_action: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct FieldTypeSummary {
    id: String,
    kind: String,
    label: String,
    stored: bool,
    #[serde(skip_serializing_if = "is_false")]
    specialized: bool,
    #[serde(skip_serializing_if = "is_false")]
    requires_default_fields_override: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct FieldTypesInput {
    directory: String,
    id: String,
    query: String,
    definition_kind: String,
    limit: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FieldTypeDetail {
    #[serde(flatten)]
    summary: FieldTypeSummary,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    definition_kinds: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    template: Option<Value>,
    #[serde(skip_serializing_if = "String::is_empty")]
    usage: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FieldTypesOutput {
    field_types: Option<Vec<FieldTypeDetail>>,
    next_action: String,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct ReconcileInput {
    directory: String,
    selected_leaf: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WriteOutput {
    applied: bool,
    primary_file: String,
    #[serde(rename = "snapshotId")]
    snapshot_id: String,
    files: Vec<String>,
    diff: String,
}

/// Runs a server command; a `null` result becomes the default response and
/// errors read `command: cause`.
pub(crate) fn call_command<Request: Serialize, Response: serde::de::DeserializeOwned + Default>(
    session: &CliSession,
    command: &str,
    request: &Request,
) -> Result<Response, CliError> {
    let params = crate::output(request).unwrap_or(Value::Null);
    session
        .call::<Option<Response>>(command, params)
        .map(Option::unwrap_or_default)
}

/// A scaffold that creates more files than this lists them instead of
/// repeating their content.
const MOST_SHOWN_FILES: usize = 8;

fn scaffold_tool(runtime: &ToolCall<'_>, input: ScaffoldInput) -> Result<ScaffoldOutput, CliError> {
    let family = input.family.trim().to_lowercase();
    if family != "shopware" && family != "symfony" {
        return Err(CliError::fail("family must be shopware or symfony"));
    }
    let kind = input.kind.trim().to_lowercase();
    if kind.is_empty() {
        return Err(CliError::fail("kind is required"));
    }
    let directory = runtime.resolve_path(&input.directory)?;
    // A scaffold without a placeholder takes no name.
    let named = !swlsp_integration::scaffolds()
        .iter()
        .any(|scaffold| scaffold.kind == kind && scaffold.name_placeholder.is_empty());
    if named && input.name.trim().is_empty() {
        return Err(CliError::fail("name is required"));
    }
    runtime.with_session(|session| {
        let directory_uri = swlsp_uriutil::file_uri(&directory);
        let (edit, primary, version, notes) = if family == "symfony" {
            let response: scaffold::SymfonyScaffoldResponse = call_command(
                session,
                scaffold::CREATE_SYMFONY_SCAFFOLD_COMMAND,
                &scaffold::SymfonyScaffoldRequest {
                    kind: kind.clone(),
                    directory_uri,
                    name: input.name.clone(),
                },
            )?;
            (
                Some(create_file_workspace_edit(
                    &response.file_uri,
                    &response.content,
                )),
                response.file_uri,
                String::new(),
                Vec::new(),
            )
        } else {
            let response: scaffold::ShopwareResponse = call_command(
                session,
                scaffold::CREATE_SHOPWARE_SCAFFOLD_COMMAND,
                &scaffold::ShopwareRequest {
                    kind: kind.clone(),
                    directory_uri,
                    name: input.name.clone(),
                    options: input.options.clone(),
                },
            )?;
            (
                response.edit,
                response.primary_file_uri,
                response.shopware_version,
                response.notes,
            )
        };
        let Some(edit) = &edit else {
            return Err(CliError::fail("command returned no workspace edit"));
        };
        let created = created_uris(edit);
        let listed = created.len() > MOST_SHOWN_FILES;
        let (files, diff) = write_edit(runtime, session, edit, input.write, |uri| {
            !listed || !created.contains(&uri) || uri == primary
        })?;
        Ok(ScaffoldOutput {
            family: family.clone(),
            kind: kind.clone(),
            applied: input.write,
            primary_file: runtime.output_uri(&primary),
            files,
            diff,
            shopware_version: version,
            notes,
        })
    })
}

/// Generates the Administration API service of a controller, or adds the
/// actions an existing service lacks.
fn api_service(
    runtime: &ToolCall<'_>,
    input: ApiServiceInput,
) -> Result<ApiServiceOutput, CliError> {
    let uri = runtime.input_uri(&input.path, true)?;
    runtime.with_session(|session| {
        let response: ApiServiceResponse = call_command(
            session,
            GENERATE_API_SERVICE_COMMAND,
            &ApiServiceRequest {
                uri: uri.clone(),
                class_name: input.class_name.clone(),
                method: input.method.clone(),
            },
        )?;
        let (files, diff) =
            apply_mcp_workspace_edit(runtime, session, response.edit.as_ref(), input.write)?;
        Ok(ApiServiceOutput {
            applied: input.write,
            created: response.created,
            primary_file: runtime.output_uri(&response.primary_file_uri),
            methods: response.methods,
            files,
            diff,
        })
    })
}

/// Describes and generates the Administration modules of a plugin.
fn admin_module(
    runtime: &ToolCall<'_>,
    input: AdminModuleInput,
) -> Result<AdminModuleOutput, CliError> {
    let directory_uri = runtime.input_uri(&input.directory, true)?;
    runtime.with_session(|session| {
        let response: AdminModuleGenerateResponse = call_command(
            session,
            GENERATE_ADMIN_MODULE_COMMAND,
            &AdminModuleGenerateRequest {
                directory_uri: directory_uri.clone(),
                entities: input.entities.clone(),
            },
        )?;
        let description = runtime.output_uri(&response.primary_file_uri);
        let (files, diff) = match response.edit.as_ref() {
            // A module is a dozen new files: listing them is enough.
            Some(edit) => {
                let created = created_uris(edit);
                write_edit(runtime, session, edit, input.write, |uri| {
                    !created.contains(&uri) || uri == response.primary_file_uri
                })?
            }
            None => (Vec::new(), String::new()),
        };
        let next_action = if files.is_empty() {
            format!("Every module is up to date. Edit {description} to change one, then call this tool again without entities.")
        } else if input.write {
            format!("Build the Administration of the shop to see the modules. To change labels, columns, cards or inputs edit {description}, not the files below generated/, then call this tool again without entities.")
        } else {
            "Nothing was written. Call this tool again with write=true.".to_owned()
        };
        Ok(AdminModuleOutput {
            applied: input.write && !files.is_empty(),
            description,
            modules: response.modules,
            files,
            diff,
            notes: response.notes,
            format: if input.entities.is_empty() {
                ""
            } else {
                swlsp_shopware_adminmodule::FORMAT
            },
            next_action,
        })
    })
}

fn created_uris(edit: &WorkspaceEdit) -> Vec<&str> {
    edit.document_changes
        .iter()
        .filter(|change| change.kind == CREATE_FILE_OPERATION)
        .map(|change| change.uri.as_str())
        .collect()
}

fn create_file_workspace_edit(uri: &str, content: &str) -> WorkspaceEdit {
    WorkspaceEdit {
        document_changes: vec![
            DocumentChange {
                kind: CREATE_FILE_OPERATION.into(),
                uri: uri.to_owned(),
                ..DocumentChange::default()
            },
            DocumentChange {
                text_document: Some(OptionalVersionedTextDocumentIdentifier {
                    uri: uri.to_owned(),
                    version: None,
                }),
                edits: vec![TextEdit::new(Range::default(), content)],
                ..DocumentChange::default()
            },
        ],
        ..WorkspaceEdit::default()
    }
}

fn apply_mcp_workspace_edit(
    runtime: &McpRuntime,
    session: &CliSession,
    edit: Option<&WorkspaceEdit>,
    write: bool,
) -> Result<(Vec<String>, String), CliError> {
    let Some(edit) = edit else {
        return Err(CliError::fail("command returned no workspace edit"));
    };
    write_edit(runtime, session, edit, write, |_| true)
}

/// The URIs of the files `edit` touches.
pub(crate) fn edit_uris(edit: &WorkspaceEdit) -> std::collections::BTreeSet<&str> {
    edit.changes
        .keys()
        .map(String::as_str)
        .chain(edit.document_changes.iter().map(changed_uri))
        .collect()
}

fn changed_uri(change: &DocumentChange) -> &str {
    change
        .text_document
        .as_ref()
        .map_or(change.uri.as_str(), |document| document.uri.as_str())
}

/// Validates `edit` and writes it when `write` is set. Returns every path it
/// touches and the diff of the files `shown` selects.
///
/// Written files are indexed before this returns: the next call of an agent
/// follows faster than the file watcher reports them.
pub(crate) fn write_edit(
    runtime: &McpRuntime,
    session: &CliSession,
    edit: &WorkspaceEdit,
    write: bool,
    shown: impl Fn(&str) -> bool,
) -> Result<(Vec<String>, String), CliError> {
    runtime.validate_workspace_edit(edit)?;
    let visible = WorkspaceEdit {
        changes: edit
            .changes
            .iter()
            .filter(|(uri, _)| shown(uri))
            .map(|(uri, edits)| (uri.clone(), edits.clone()))
            .collect(),
        document_changes: edit
            .document_changes
            .iter()
            .filter(|change| shown(changed_uri(change)))
            .cloned()
            .collect(),
        ..WorkspaceEdit::default()
    };
    let mut diff = Vec::new();
    apply_workspace_edit(
        &mut diff,
        Some(&visible),
        EditMode {
            write: false,
            diff: true,
        },
    )?;
    if write {
        apply_workspace_edit(
            &mut Vec::new(),
            Some(edit),
            EditMode {
                write: true,
                diff: false,
            },
        )?;
        session.call::<Value>("shopware/index/files", json!({"uris": edit_uris(edit)}))?;
    }
    Ok((
        runtime.workspace_edit_paths(edit),
        String::from_utf8_lossy(&diff).into_owned(),
    ))
}

fn bootstrap_response(
    runtime: &ToolCall<'_>,
    directory: &str,
) -> Result<EntitySchemaBootstrapResponse, CliError> {
    let directory_uri = runtime.input_uri(directory, true)?;
    runtime.with_session(|session| {
        call_command(
            session,
            scaffold::ENTITY_SCHEMA_BOOTSTRAP_COMMAND,
            &EntitySchemaBootstrapRequest { directory_uri },
        )
    })
}

fn field_type_id(field_type: &EntitySchemaFieldType) -> String {
    if field_type.id.trim().is_empty() {
        field_type.kind.clone()
    } else {
        field_type.id.clone()
    }
}

fn summarize(field_type: &EntitySchemaFieldType) -> FieldTypeSummary {
    FieldTypeSummary {
        id: field_type_id(field_type),
        kind: field_type.kind.clone(),
        label: field_type.label.clone(),
        stored: field_type.stored,
        specialized: field_type.template.is_some(),
        requires_default_fields_override: field_type.requires_default_fields_override,
    }
}

fn field_types(
    runtime: &ToolCall<'_>,
    input: FieldTypesInput,
) -> Result<FieldTypesOutput, CliError> {
    let limit = bounded_limit(input.limit, 100, 200, "limit")? as usize;
    let bootstrap = bootstrap_response(runtime, &input.directory)?;
    if !input.definition_kind.is_empty()
        && !bootstrap.definition_kinds.contains(&input.definition_kind)
    {
        return Err(CliError::fail(format!(
            "definition kind {:?} is unavailable for Shopware constraint {:?}",
            input.definition_kind, bootstrap.plugin.shopware_version
        )));
    }
    let exact_id = input.id.trim().to_owned();
    let query = input.query.trim().to_lowercase();
    let mut result: Option<Vec<FieldTypeDetail>> = None;
    for field_type in &bootstrap.field_types {
        let id = field_type_id(field_type);
        if !exact_id.is_empty()
            && !id.eq_ignore_ascii_case(&exact_id)
            && id.to_lowercase() != exact_id.to_lowercase()
        {
            continue;
        }
        if !input.definition_kind.is_empty()
            && !field_type.definition_kinds.contains(&input.definition_kind)
        {
            continue;
        }
        if !query.is_empty()
            && !format!("{id} {} {}", field_type.kind, field_type.label)
                .to_lowercase()
                .contains(&query)
        {
            continue;
        }
        let mut detail = FieldTypeDetail {
            summary: summarize(field_type),
            definition_kinds: Vec::new(),
            template: None,
            usage: String::new(),
        };
        if !exact_id.is_empty() {
            detail.definition_kinds = field_type.definition_kinds.clone();
            detail.template = field_template(field_type);
            detail.usage = field_type_usage(field_type).to_owned();
        }
        let list = result.get_or_insert_with(Vec::new);
        list.push(detail);
        if list.len() >= limit {
            break;
        }
    }
    if !exact_id.is_empty() && result.as_ref().is_none_or(Vec::is_empty) {
        return Err(CliError::fail(format!(
            "field type {:?} is unavailable; call shopware_entity_schema_field_types without id to list valid ids",
            exact_id
        )));
    }
    let next_action = if exact_id.is_empty() {
        "Call shopware_entity_schema_field_types again with one exact id to receive its copyable template."
    } else {
        "Replace the example identifiers and set the options of template, then give it as a field to shopware_entity_schema_write."
    };
    Ok(FieldTypesOutput {
        field_types: result,
        next_action: next_action.into(),
    })
}

fn field_template(field_type: &EntitySchemaFieldType) -> Option<Value> {
    let field = match &field_type.template {
        Some(template) => {
            let mut field = template.clone();
            field.id = "replace-me".into();
            field.editable = true;
            field.raw = String::new();
            field
        }
        None => basic_field_template(&field_type.kind),
    };
    match crate::output(&field) {
        Ok(Value::Object(map)) => Some(Value::Object(map)),
        _ => None,
    }
}

fn basic_field_template(kind: &str) -> FieldSpec {
    const TARGET_DEFINITION: &str = "Vendor\\Plugin\\Content\\ReplaceMe\\ReplaceMeDefinition";
    const TARGET_ENTITY: &str = "Vendor\\Plugin\\Content\\ReplaceMe\\ReplaceMeEntity";
    const TARGET_COLLECTION: &str = "Vendor\\Plugin\\Content\\ReplaceMe\\ReplaceMeCollection";
    let mut field = FieldSpec {
        id: "replace-me".into(),
        kind: kind.to_owned(),
        property_name: "replaceMe".into(),
        storage_name: "replace_me".into(),
        editable: true,
        ..FieldSpec::default()
    };
    match kind {
        es::FIELD_ID => {
            field.id = "id".into();
            field.property_name = "id".into();
            field.storage_name = "id".into();
            field.required = true;
            field.primary = true;
        }
        es::FIELD_AUTO_INCREMENT => {
            field.property_name = "autoIncrement".into();
            field.storage_name = "auto_increment".into();
            field.required = true;
        }
        es::FIELD_VERSION => {
            field.property_name = "versionId".into();
            field.storage_name = "version_id".into();
            field.required = true;
            field.primary = true;
        }
        es::FIELD_CREATED_AT => {
            field.property_name = "createdAt".into();
            field.storage_name = "created_at".into();
            field.required = true;
        }
        es::FIELD_UPDATED_AT => {
            field.property_name = "updatedAt".into();
            field.storage_name = "updated_at".into();
        }
        es::FIELD_HIERARCHY => {
            field.property_name = "children".into();
            field.storage_name = String::new();
        }
        es::FIELD_REFERENCE_VERSION => {
            field.property_name = "replaceMeVersionId".into();
            field.storage_name = "replace_me_version_id".into();
            field.target_definition_class = TARGET_DEFINITION.into();
        }
        es::FIELD_FOREIGN_KEY => {
            field.property_name = "replaceMeId".into();
            field.storage_name = "replace_me_id".into();
            field.target_definition_class = TARGET_DEFINITION.into();
            field.reference_field = "id".into();
            field.reference_storage_name = "id".into();
        }
        es::FIELD_MANY_TO_ONE | es::FIELD_ONE_TO_ONE => {
            field.foreign_key_property_name = "replaceMeId".into();
            field.storage_name = "replace_me_id".into();
            field.target_definition_class = TARGET_DEFINITION.into();
            field.target_entity_class = TARGET_ENTITY.into();
            field.target_collection_class = TARGET_COLLECTION.into();
            field.target_entity_name = "replace_me".into();
            field.reference_field = "id".into();
            field.reference_storage_name = "id".into();
        }
        es::FIELD_ONE_TO_MANY => {
            field.property_name = "replaceMes".into();
            field.storage_name = String::new();
            field.target_definition_class = TARGET_DEFINITION.into();
            field.target_entity_class = TARGET_ENTITY.into();
            field.target_collection_class = TARGET_COLLECTION.into();
            field.target_entity_name = "replace_me".into();
            field.reference_storage_name = "owner_id".into();
            field.source_column = "id".into();
        }
        es::FIELD_MANY_TO_MANY => {
            field.property_name = "replaceMes".into();
            field.storage_name = String::new();
            field.target_definition_class = TARGET_DEFINITION.into();
            field.target_entity_class = TARGET_ENTITY.into();
            field.target_collection_class = TARGET_COLLECTION.into();
            field.target_entity_name = "replace_me".into();
            field.mapping_definition_class =
                "Vendor\\Plugin\\Content\\ReplaceMe\\ReplaceMeMappingDefinition".into();
            field.mapping_local_column = "owner_id".into();
            field.mapping_reference_column = "replace_me_id".into();
            field.source_column = "id".into();
            field.reference_field = "id".into();
        }
        _ => {}
    }
    field
}

fn field_type_usage(field_type: &EntitySchemaFieldType) -> &'static str {
    if field_type.template.is_some() {
        return "Copy the complete template and retain implementation unchanged. Replace id and only the storage/property values that are not fixed by the returned implementation metadata.";
    }
    match field_type.kind.as_str() {
        es::FIELD_MANY_TO_ONE
        | es::FIELD_ONE_TO_ONE
        | es::FIELD_ONE_TO_MANY
        | es::FIELD_MANY_TO_MANY
        | es::FIELD_FOREIGN_KEY
        | es::FIELD_REFERENCE_VERSION => {
            "{kind, propertyName, targetEntityName} is enough for an indexed target: classes, columns and the version field are derived. To set them yourself, replace every ReplaceMe value; shopware_dal_entities describes the target."
        }
        es::FIELD_ENUM => {
            "Replace the example identifiers and set enumClass, enumCase, and enumBackingType to string or int."
        }
        es::FIELD_CREATED_AT | es::FIELD_UPDATED_AT => {
            "Normal EntityDefinition classes inherit this field already. Add it only for a mapping or an explicit defaultFields override advertised by the catalog."
        }
        es::FIELD_HIERARCHY => {
            "Use exactly one hierarchy row. The server derives parent FK, associations, and version pairing; do not add those rows separately."
        }
        _ => {
            "{kind, propertyName} is enough; the column is derived. Set translated=true for translation storage; leave createdAt and updatedAt implicit on normal entities."
        }
    }
}

fn reconcile(runtime: &ToolCall<'_>, input: ReconcileInput) -> Result<WriteOutput, CliError> {
    let directory_uri = runtime.input_uri(&input.directory, true)?;
    runtime.with_session(|session| {
        let response: EntitySchemaApplyResponse = call_command(
            session,
            scaffold::ENTITY_SCHEMA_RECONCILE_COMMAND,
            &EntitySchemaReconcileRequest {
                directory_uri: directory_uri.clone(),
                selected_leaf: input.selected_leaf.clone(),
            },
        )?;
        runtime.apply_entity_schema_response(session, response)
    })
}

impl McpRuntime {
    /// A validated workspace path as a file URI (empty when optional and
    /// not given).
    fn input_uri(&self, value: &str, required: bool) -> Result<String, CliError> {
        if value.trim().is_empty() {
            if required {
                return Err(CliError::fail("path is required"));
            }
            return Ok(String::new());
        }
        let path = self.resolve_path(value)?;
        Ok(swlsp_uriutil::file_uri(&path))
    }

    pub(crate) fn preview_request(
        &self,
        mut spec: EntitySpec,
        drift_decision: String,
    ) -> Result<EntitySchemaPreviewRequest, CliError> {
        for (name, target, required) in [
            ("spec.pluginRootUri", &mut spec.plugin_root_uri, true),
            ("spec.directoryUri", &mut spec.directory_uri, false),
            ("spec.definitionUri", &mut spec.definition_uri, false),
            ("spec.entityUri", &mut spec.entity_uri, false),
            ("spec.collectionUri", &mut spec.collection_uri, false),
            ("spec.serviceUri", &mut spec.service_uri, false),
        ] {
            *target = self
                .input_uri(target, required)
                .map_err(|error| CliError::fail(format!("{name}: {}", error.message)))?;
        }
        if let Some(translation) = spec.translation.as_mut() {
            for (name, target) in [
                (
                    "spec.translation.definitionUri",
                    &mut translation.definition_uri,
                ),
                ("spec.translation.entityUri", &mut translation.entity_uri),
                (
                    "spec.translation.collectionUri",
                    &mut translation.collection_uri,
                ),
            ] {
                *target = self
                    .input_uri(target, false)
                    .map_err(|error| CliError::fail(format!("{name}: {}", error.message)))?;
            }
        }
        Ok(EntitySchemaPreviewRequest {
            spec,
            drift_decision,
            ..EntitySchemaPreviewRequest::default()
        })
    }

    fn apply_entity_schema_response(
        &self,
        session: &CliSession,
        response: EntitySchemaApplyResponse,
    ) -> Result<WriteOutput, CliError> {
        let Some(edit) = response.edit.as_ref() else {
            return Err(CliError::fail("command returned no workspace edit"));
        };
        // Snapshots are for the server; their JSON tells a caller nothing.
        let (files, diff) = write_edit(self, session, edit, true, |uri| !uri.ends_with(".json"))?;
        Ok(WriteOutput {
            applied: true,
            primary_file: self.output_uri(&response.primary_file_uri),
            snapshot_id: response.snapshot_id,
            files,
            diff,
        })
    }
}
