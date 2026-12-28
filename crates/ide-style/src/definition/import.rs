use swlsp_lsp::{Context, DefinitionRequest, GotoDefinitionProvider};
use swlsp_lsp_protocol as protocol;

use crate::definition::common::{ext_lower, request_offset, request_uri};
use crate::imports::{import_at, resolve_import};

/// Goes from an `@import`, `@use` or `@forward` to the stylesheet it loads.
pub struct ImportDefinitionProvider {
    project_root: String,
}

impl ImportDefinitionProvider {
    pub fn new(project_root: impl Into<String>) -> Self {
        Self {
            project_root: project_root.into(),
        }
    }
}

impl GotoDefinitionProvider for ImportDefinitionProvider {
    fn get_definition(
        &self,
        _ctx: &Context,
        request: &DefinitionRequest,
    ) -> Vec<protocol::Location> {
        let (Some(root), Some(offset)) = (request.root.as_ref(), request_offset(request)) else {
            return Vec::new();
        };
        let Ok(path) = swlsp_uriutil::path(request_uri(request)) else {
            return Vec::new();
        };
        if !matches!(ext_lower(&path).as_str(), ".scss" | ".vue") {
            return Vec::new();
        }
        import_at(root, offset)
            .and_then(|url| resolve_import(&self.project_root, &path, &url))
            .map(|file| protocol::Location {
                uri: swlsp_uriutil::file_uri(&file),
                range: protocol::Range::default(),
            })
            .into_iter()
            .collect()
    }
}
