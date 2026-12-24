//! Manifest permission edits shared by app scripts and Admin SDK inspections.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use swlsp_extension::AppPrivilege;
use swlsp_language::LanguageId;
use swlsp_lsp::{
    BoxError, Context, FixContext, FixId, FixPresentation, FixResolution, QuickFix,
    RewriteQuickFix, bind_fix,
};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_xml::query as xmlquery;
use swlsp_rewrite::{Builder, DocumentPlan, WorkspacePlan};
use swlsp_syntax::SyntaxNodeExt;
use swlsp_textutil::html_escape;
use swlsp_uriutil::file_uri;

use crate::inspections::{BindProblems, resolve_anchor};

pub const ADD_APP_READ_PERMISSION_FIX_ID: &str = "add-app-read-permission";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct AppPermissionPayload {
    #[serde(default)]
    pub entity: String,
    #[serde(default)]
    pub manifest: String,
    #[serde(default)]
    pub upsert: bool,
}

pub(crate) fn permission_binding(
    read_code: &'static str,
    write_code: Option<&'static str>,
) -> BindProblems {
    Arc::new(move |code, payload| {
        use AppPrivilege::*;
        let privileges: &[AppPrivilege] = if code.as_str() == read_code {
            &[Read]
        } else if Some(code.as_str()) == write_code {
            match payload.get("operation").and_then(serde_json::Value::as_str) {
                Some("delete") => &[Delete],
                Some("update") => &[Update],
                Some("upsert") => &[Create, Update],
                _ => return Vec::new(),
            }
        } else {
            return Vec::new();
        };
        let field = |name: &str| {
            payload
                .get(name)
                .and_then(serde_json::Value::as_str)
                .filter(|s| !s.is_empty())
        };
        let (Some(entity), Some(manifest)) = (field("entity"), field("manifest")) else {
            return Vec::new();
        };
        privileges
            .iter()
            .map(|privilege| {
                bind_fix(
                    AppPermissionFix(*privilege).key(),
                    AppPermissionPayload {
                        entity: entity.to_owned(),
                        manifest: manifest.to_owned(),
                        upsert: privileges.len() > 1,
                    },
                )
            })
            .collect()
    })
}

pub(crate) struct AppPermissionFix(pub AppPrivilege);

impl AppPermissionFix {
    fn key(&self) -> &'static str {
        match self.0 {
            AppPrivilege::Read => ADD_APP_READ_PERMISSION_FIX_ID,
            AppPrivilege::Create => "add-app-create-permission",
            AppPrivilege::Update => "add-app-update-permission",
            AppPrivilege::Delete => "add-app-delete-permission",
        }
    }
}

impl QuickFix for AppPermissionFix {
    fn id(&self) -> FixId {
        FixId::from(self.key())
    }

    fn present(
        &self,
        _ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        let payload: AppPermissionPayload = fix.fix_payload()?;
        if payload.entity.is_empty() || payload.manifest.is_empty() {
            return Ok(None);
        }
        Ok(Some(FixPresentation {
            title: format!("Add {} permission for '{}'", self.0.name(), payload.entity),
            kind: Some(protocol::CodeActionKind::QUICKFIX),
            preferred: self.0 == AppPrivilege::Read,
            resolution: FixResolution::Lazy,
        }))
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for AppPermissionFix {
    fn supports_fix_all(&self) -> bool {
        false
    }

    fn build(&self, ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        let payload: AppPermissionPayload = fix.fix_payload()?;
        resolve_anchor(fix)?;
        let manifest_uri = file_uri(&payload.manifest);
        let target = fix.documents.resolve_document(ctx, &manifest_uri)?;
        let document = &target.document;
        let root = match (document.language, document.root()) {
            (Some(LanguageId::Xml), Some(root)) => root,
            _ => return Err("app manifest has no XML syntax tree".into()),
        };
        let Some(manifest) = xmlquery::elements(&root, &["manifest"]).into_iter().next() else {
            return Err("app manifest root is missing".into());
        };
        let permissions = xmlquery::child_element(&manifest, &["permissions"]);
        if let Some(permissions) = &permissions {
            for grant in xmlquery::child_elements(permissions, &[]) {
                let operation = xmlquery::element_name(&grant).unwrap_or_default();
                let value = xmlquery::text_content(&grant);
                let covers = |privilege: AppPrivilege| {
                    privilege
                        .granted_entity(&operation, value.trim())
                        .is_some_and(|name| name == payload.entity || name == "*")
                };
                if covers(self.0)
                    || (payload.upsert
                        && (covers(AppPrivilege::Create) || covers(AppPrivilege::Update)))
                {
                    return Err(
                        format!("permission for {:?} already exists", payload.entity).into(),
                    );
                }
            }
        }
        let entity = html_escape(&payload.entity);
        let source = document.source();
        let mut builder = Builder::new(source);
        let tag = self.0.name();
        let grant = format!("<{tag}>{entity}</{tag}>");
        if let Some(permissions) = &permissions {
            let range = permissions.range_trimmed_trivia();
            let text = &source[usize::from(range.start())..usize::from(range.end())];
            if let Some(open) = text.strip_suffix("/>") {
                builder
                    .replace_range(range, format!("{}>{grant}</permissions>", open.trim_end()))?;
            } else {
                let (offset, insertion) = xml_child_insertion(
                    source,
                    range.start().into(),
                    range.end().into(),
                    "permissions",
                    &grant,
                )?;
                builder.insert(offset, insertion)?;
            }
        } else {
            let range = manifest.range_trimmed_trivia();
            let (offset, insertion) = xml_child_insertion(
                source,
                range.start().into(),
                range.end().into(),
                "manifest",
                &format!("<permissions>\n        {grant}\n    </permissions>"),
            )?;
            builder.insert(offset, insertion)?;
        }
        let edits = builder.finish()?;
        Ok(WorkspacePlan {
            documents: vec![DocumentPlan::new(
                manifest_uri,
                target.version,
                document.source_arc().clone(),
                edits,
            )],
            ..WorkspacePlan::default()
        })
    }
}

/// The offset and text inserting `child` before the closing tag of `parent`,
/// indented one level below it.
fn xml_child_insertion(
    source: &str,
    start: u32,
    end: u32,
    parent: &str,
    child: &str,
) -> Result<(u32, String), BoxError> {
    if start > end || end as usize > source.len() {
        return Err(format!("{parent} element range changed").into());
    }
    let fragment = &source.as_bytes()[start as usize..end as usize];
    let needle = format!("</{parent}");
    let Some(relative) = fragment
        .windows(needle.len())
        .rposition(|window| window == needle.as_bytes())
    else {
        return Err(format!("{parent} closing tag is missing").into());
    };
    let closing = start as usize + relative;
    let bytes = source.as_bytes();
    let mut line_start = closing;
    while line_start > 0 && bytes[line_start - 1] != b'\n' {
        line_start -= 1;
    }
    let indent = &source[line_start..closing];
    if indent.trim().is_empty() {
        return Ok((line_start as u32, format!("{indent}    {child}\n")));
    }
    Ok((closing as u32, child.to_owned()))
}
