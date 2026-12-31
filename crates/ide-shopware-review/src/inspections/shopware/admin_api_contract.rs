//! The `shopware.admin.api_contract` inspection.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use swlsp_language::LanguageId;
use swlsp_lsp::{
    BoundFix, BoxError, Context, DiagnosticId, FixContext, FixPresentation, Inspection,
    InspectionDefinition, InspectionScope, ProblemDefinition, bind_fix,
};
use swlsp_lsp_protocol as protocol;
use swlsp_php::PhpIndex;
use swlsp_rewrite::{Builder, HandleError, WorkspacePlan};
use swlsp_symfony::RouteIndexer;

use crate::api_service::{
    client_controllers, client_tags, client_update, controller_named, replacement,
};
use crate::diagnostics::{ADMIN_API_CONTRACT_CODES, AdminApiContractAnalyzer};
use crate::inspections::inspection::{BindProblems, BoundInspection};
use crate::inspections::{SimpleRewriteFix, rewrite_node_bound_fixes, simple_fix};

pub const ADD_API_TYPE_MEMBER_FIX_ID: &str = "admin-api-add-type-member";
pub const UPDATE_API_CLIENT_FIX_ID: &str = "admin-api-update-client";

/// A member to add to the declared type of a request: `insert` goes after
/// the byte `insert_at`, which follows `expected`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AddTypeMemberPayload {
    title: String,
    insert_at: Option<u32>,
    expected: String,
    insert: String,
}

/// Adds the key the controller reads to the type the request is declared
/// with. The type is elsewhere in the file than the reported request.
struct AddTypeMemberFix;

impl SimpleRewriteFix for AddTypeMemberFix {
    type Payload = AddTypeMemberPayload;

    fn id(&self) -> &'static str {
        ADD_API_TYPE_MEMBER_FIX_ID
    }

    fn present(
        &self,
        _: &Context,
        _: &FixContext,
        payload: &AddTypeMemberPayload,
    ) -> Result<Option<FixPresentation>, BoxError> {
        if payload.title.is_empty() || payload.insert.is_empty() {
            return Ok(None);
        }
        Ok(Some(
            FixPresentation::quick_fix(&payload.title).preferred(false),
        ))
    }

    fn build(
        &self,
        _: &Context,
        fix: &FixContext,
        payload: AddTypeMemberPayload,
    ) -> Result<WorkspacePlan, BoxError> {
        fix.resolve_anchor()?;
        let source = fix.source();
        let offset = payload.insert_at.ok_or(HandleError::Stale)?;
        let before = source.get(..offset as usize).ok_or(HandleError::Stale)?;
        if payload.expected.is_empty() || !before.ends_with(&payload.expected) {
            return Err(Box::new(HandleError::Stale));
        }
        let mut builder = Builder::new(source);
        builder.insert(offset, payload.insert)?;
        fix.finish_builder(&builder)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct UpdateClientPayload {
    /// The title of the fix.
    update_client: String,
}

/// Writes a service file as it is generated from the controller it names.
struct UpdateClientFix(Option<PhpIndex>);

impl SimpleRewriteFix for UpdateClientFix {
    type Payload = UpdateClientPayload;

    fn id(&self) -> &'static str {
        UPDATE_API_CLIENT_FIX_ID
    }

    fn present(
        &self,
        _: &Context,
        _: &FixContext,
        payload: &UpdateClientPayload,
    ) -> Result<Option<FixPresentation>, BoxError> {
        if payload.update_client.is_empty() {
            return Ok(None);
        }
        Ok(Some(FixPresentation::quick_fix(&payload.update_client)))
    }

    fn build(
        &self,
        _: &Context,
        fix: &FixContext,
        _: UpdateClientPayload,
    ) -> Result<WorkspacePlan, BoxError> {
        fix.resolve_anchor()?;
        let document = &fix.document;
        let root = document.root().ok_or(HandleError::Stale)?;
        let tags = client_tags(&root, document.source());
        let php = self.0.as_ref().ok_or(HandleError::Stale)?;
        let controllers = client_controllers(&tags, |name| controller_named(php, name))
            .map_err(|_| HandleError::Stale)?;
        let update = client_update(document, &controllers)?.ok_or(HandleError::Stale)?;
        let (range, text) = replacement(document.source(), &update.source);
        let mut builder = Builder::new(document.source());
        builder.replace_range(range, text)?;
        fix.finish_builder(&builder)
    }
}

/// Administration requests and response types, checked against the
/// controller that answers the route.
pub fn new_admin_api_contract(
    routes: Option<Arc<RouteIndexer>>,
    php: Option<PhpIndex>,
) -> Arc<dyn Inspection> {
    let bind: BindProblems = Arc::new(
        |_: &DiagnosticId, payload: &Map<String, Value>| -> Vec<BoundFix> {
            if payload.contains_key("insertAt") {
                let value: AddTypeMemberPayload =
                    serde_json::from_value(Value::Object(payload.clone())).unwrap_or_default();
                return vec![bind_fix(ADD_API_TYPE_MEMBER_FIX_ID, value)];
            }
            if payload.contains_key("updateClient") {
                let value: UpdateClientPayload =
                    serde_json::from_value(Value::Object(payload.clone())).unwrap_or_default();
                return vec![bind_fix(UPDATE_API_CLIENT_FIX_ID, value)];
            }
            rewrite_node_bound_fixes(payload)
        },
    );
    Arc::new(BoundInspection {
        definition: InspectionDefinition {
            id: "shopware.admin.api_contract".to_owned(),
            description: "Administration requests to an Admin API action that send a key the controller does not read or leave out one it reads, and service methods whose declared response type differs from what the controller answers. Services generated from a controller (`@admin-api-client`) that no longer match it.",
            domain: "administration",
            scope: InspectionScope::Framework,
            languages: vec![LanguageId::JavaScript],
            problems: ADMIN_API_CONTRACT_CODES
                .iter()
                .map(|code| {
                    ProblemDefinition::new(
                        *code,
                        "shopware-lsp",
                        protocol::DiagnosticSeverity::WARNING,
                    )
                })
                .collect(),
        },
        analyzers: vec![Arc::new(AdminApiContractAnalyzer::new(routes, php.clone()))],
        fixes: vec![
            simple_fix(AddTypeMemberFix),
            simple_fix(UpdateClientFix(php.clone())),
        ],
        bind: Some(bind),
    })
}
