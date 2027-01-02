//! The Administration domain: Vue components, their templates and the
//! Administration's runtime registries.

pub mod callhierarchy;
pub mod codelens;
pub mod definition;
pub mod folding;
pub mod highlight;
pub mod hover;
pub mod linkedediting;
mod observer;
pub mod reference;
pub mod selection;
pub mod semantic;
pub mod symbol;

use std::sync::Arc;

use swlsp_ide::{Domain, Registrar, Services};
use swlsp_language::LanguageId;
use swlsp_lsp::comment_suppression_reader;

pub use observer::{is_administration_path, register_administration_document_observer};

pub const DOMAIN: Domain = Domain {
    id: "administration",
    register,
};

fn register(server: &Registrar<'_>, s: &Services) {
    server.suppressions(
        LanguageId::JavaScript,
        comment_suppression_reader(&[
            swlsp_parser_js::syntax::TK_LINE_COMMENT,
            swlsp_parser_js::syntax::TK_BLOCK_COMMENT,
        ]),
    );
    if !server.domain_enabled("administration") {
        return;
    }
    let admin = s.get::<swlsp_admin::AdminComponentIndexer>();
    let routes = s.value::<swlsp_admin::AdminApiRoutes>().0.clone();
    let admin_api_requests = s.get::<swlsp_admin::ApiRequestIndex>();
    register_administration_document_observer(server, admin.clone(), Some(s.paths.clone()));

    let Some(admin) = &admin else {
        return;
    };
    let index = || admin.clone();
    server.definition(Arc::new(crate::definition::AdminDefinitionProvider::new(
        index(),
    )));
    server.definition(Arc::new(
        crate::definition::AdminApiRouteDefinitionProvider::new(routes.clone()),
    ));
    server.references(Arc::new(crate::reference::AdminReferenceProvider::new(
        Some(index()),
    )));
    if let Some(requests) = &admin_api_requests {
        server.references(Arc::new(
            crate::reference::AdminApiRouteReferenceProvider::new(routes, requests.clone()),
        ));
    }
    server.hover(Arc::new(crate::hover::AdminHoverProvider::new(
        s.root.clone(),
        index(),
    )));
    server.code_lens(Arc::new(codelens::AdminComponentCodeLensProvider::new(
        Some(index()),
    )));
    server.code_lens(Arc::new(
        codelens::AdminBlockCollisionCodeLensProvider::new(
            index(),
            s.get::<swlsp_extension::ExtensionIndexer>(),
        ),
    ));
    server.code_lens(Arc::new(
        codelens::AdminMemberCollisionCodeLensProvider::new(
            index(),
            s.get::<swlsp_extension::ExtensionIndexer>(),
        ),
    ));
    server.workspace_symbol_source(Arc::new(crate::symbol::AdminWorkspaceSymbolProvider::new(
        Some(index()),
    )));
    server.document_symbol(Arc::new(crate::symbol::AdminDocumentSymbolProvider::new(
        Some(index()),
    )));
    server.document_highlight(Arc::new(
        crate::highlight::AdminDocumentHighlightProvider::new(Some(index())),
    ));
    server.call_hierarchy(Arc::new(
        crate::callhierarchy::AdminCallHierarchyProvider::new(index()),
    ));
    server.linked_editing(Arc::new(
        crate::linkedediting::AdminLinkedEditingProvider::new(),
    ));
    server.folding_range(Arc::new(crate::folding::AdminFoldingProvider::new()));
    server.selection_range(Arc::new(
        crate::selection::AdminSelectionRangeProvider::new(),
    ));
    server.semantic_tokens(Arc::new(crate::semantic::AdminMarkupProvider::new(index())));
}
