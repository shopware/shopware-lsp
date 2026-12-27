//! Command fix for missing Storefront and Administration snippets.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use swlsp_lsp::{
    BoundFix, BoxError, CommandQuickFix, Context, FixContext, FixId, FixPresentation,
    FixResolution, QuickFix, bind_fix,
};
use swlsp_lsp_protocol as protocol;

const CREATE_SNIPPET_FIX_ID: &str = "create-snippet";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CreateSnippetPayload {
    #[serde(default)]
    key: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    admin: bool,
}

pub(super) fn create_snippet(key: String, admin: bool) -> BoundFix {
    bind_fix(CREATE_SNIPPET_FIX_ID, CreateSnippetPayload { key, admin })
}

pub(super) struct CreateSnippetFix;

impl QuickFix for CreateSnippetFix {
    fn id(&self) -> FixId {
        FixId::from(CREATE_SNIPPET_FIX_ID)
    }

    fn present(
        &self,
        _ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        let payload: CreateSnippetPayload = fix.fix_payload()?;
        if payload.key.is_empty() {
            return Ok(None);
        }
        let title = if payload.admin {
            format!("Create admin snippet '{}'", payload.key)
        } else {
            format!("Create snippet '{}'", payload.key)
        };
        Ok(Some(FixPresentation {
            title,
            kind: Some(protocol::CodeActionKind::QUICKFIX),
            preferred: false,
            resolution: FixResolution::Eager,
        }))
    }

    fn as_command(&self) -> Option<&dyn CommandQuickFix> {
        Some(self)
    }
}

impl CommandQuickFix for CreateSnippetFix {
    fn build_command(
        &self,
        _ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<protocol::CommandAction>, BoxError> {
        let payload: CreateSnippetPayload = fix.fix_payload()?;
        let (command, title) = if payload.admin {
            ("shopware.createAdminSnippet", "Create Admin Snippet")
        } else {
            ("shopware.createSnippet", "Create Snippet")
        };
        Ok(Some(protocol::CommandAction {
            title: title.into(),
            command: command.into(),
            arguments: vec![
                Value::String(payload.key),
                Value::String(fix.document.uri.clone()),
            ],
        }))
    }
}
