//! PHP semantic graph LSP features:
//! semantic diagnostics, completion, definition, implementations, type
//! hierarchy, hover, references, rename, signature help, document symbols
//! and document highlights.
//!
//! Each provider builds the request's [`PhpContext`] from its document through
//! the memoized [`swlsp_lsp_phpanalysis::for_document`] analysis, so every
//! provider of one request shares one semantic pass.
//!
//! Diagnostics are reported through [`Provider::analyze`]; the application
//! registers them as the `php.semantic` problem inspection owning
//! [`DIAGNOSTIC_IDS`].

mod calls;
mod completion;
mod completion_imports;
mod diagnostics;
mod editor;
mod helpers;
mod hierarchy;
mod navigation;
mod parameter_types;
mod targets;
pub use calls::{callee_name, invocation_targets};
pub use targets::{Declaration, TypeDefinition};

#[cfg(test)]
mod tests;

use swlsp_lsp::{
    CompletionProvider, CompletionRequest, Context, DefinitionRequest, DocumentHighlightProvider,
    DocumentHighlightRequest, DocumentSymbolProvider, DocumentSymbolRequest,
    GotoDefinitionProvider, HoverProvider, HoverRequest, ImplementationProvider,
    ImplementationRequest, ProviderResult, ReferenceRequest, ReferencesProvider, RenameProvider,
    RenameRequest, SignatureHelpProvider, SignatureHelpRequest, SyntaxContext,
    TypeHierarchyPrepareRequest, TypeHierarchyProvider,
};
use swlsp_lsp_protocol as protocol;
use swlsp_php::{PhpContext, PhpIndex};

pub use diagnostics::{
    ADD_ARMS, CORRECT_CLASS_FIX_ID, ClassCorrection, ClassImport, DIAGNOSTIC_IDS,
    IMPLEMENT_METHODS_FIX_ID, IMPORT_CLASS_FIX_ID, INSPECTION, REMOVE_ARM, SOURCE,
};

/// Exposes the PHP semantic graph through LSP features. Without an index
/// only the CST outline is available.
#[derive(Clone, Default)]
pub struct Provider {
    index: Option<PhpIndex>,
    levels: Option<std::sync::Arc<swlsp_php::LanguageLevels>>,
}

impl Provider {
    pub fn new(index: Option<PhpIndex>) -> Self {
        Self {
            index,
            levels: None,
        }
    }

    pub fn with_language_levels(
        mut self,
        levels: std::sync::Arc<swlsp_php::LanguageLevels>,
    ) -> Self {
        self.levels = Some(levels);
        self
    }

    /// The PHP index the provider analyzes against.
    pub fn index(&self) -> Option<&PhpIndex> {
        self.index.as_ref()
    }

    /// The request's PHP analysis: the memoized
    /// document analysis, or a fresh unnamed analysis when the document has
    /// no file path.
    fn php_context(&self, syntax: &SyntaxContext) -> Option<PhpContext> {
        let index = self.index.as_ref()?;
        let document = syntax.document.as_deref()?;
        match swlsp_lsp_phpanalysis::for_document(index, document) {
            Ok(Some(state)) => Some(index.analyzed_snapshot_context(
                syntax.node.as_ref(),
                state.document.clone(),
                Some(state.snapshot.clone()),
            )),
            Ok(None) => None,
            Err(_) => {
                let root = syntax.root.as_ref()?;
                Some(index.document_context(
                    "",
                    i64::from(document.version),
                    syntax.node.as_ref(),
                    root,
                    document.source(),
                ))
            }
        }
    }
}

impl CompletionProvider for Provider {
    fn get_completions(
        &self,
        _ctx: &Context,
        request: &CompletionRequest,
    ) -> Vec<protocol::CompletionItem> {
        self.completions(request)
    }

    fn trigger_characters(&self) -> Vec<String> {
        [">", ":", "$", "\\"].map(String::from).to_vec()
    }
}

impl GotoDefinitionProvider for Provider {
    fn get_definition(
        &self,
        _ctx: &Context,
        request: &DefinitionRequest,
    ) -> Vec<protocol::Location> {
        self.definition(request)
    }
}

impl ImplementationProvider for Provider {
    fn get_implementation(
        &self,
        _ctx: &Context,
        request: &ImplementationRequest,
    ) -> Vec<protocol::Location> {
        self.implementation(request)
    }
}

impl TypeHierarchyProvider for Provider {
    fn prepare_type_hierarchy(
        &self,
        _ctx: &Context,
        request: &TypeHierarchyPrepareRequest,
    ) -> Vec<protocol::TypeHierarchyItem> {
        self.prepare_hierarchy(request)
    }

    fn supertypes(
        &self,
        _ctx: &Context,
        item: &protocol::TypeHierarchyItem,
    ) -> Vec<protocol::TypeHierarchyItem> {
        self.hierarchy_supertypes(item)
    }

    fn subtypes(
        &self,
        _ctx: &Context,
        item: &protocol::TypeHierarchyItem,
    ) -> Vec<protocol::TypeHierarchyItem> {
        self.hierarchy_subtypes(item)
    }
}

impl ReferencesProvider for Provider {
    fn get_references(
        &self,
        _ctx: &Context,
        request: &ReferenceRequest,
    ) -> ProviderResult<Vec<protocol::Location>> {
        Ok(self.references(request))
    }
}

impl HoverProvider for Provider {
    fn get_hover(
        &self,
        _ctx: &Context,
        request: &HoverRequest,
    ) -> ProviderResult<Option<protocol::Hover>> {
        Ok(self.hover(request))
    }
}

impl SignatureHelpProvider for Provider {
    fn get_signature_help(
        &self,
        _ctx: &Context,
        request: &SignatureHelpRequest,
    ) -> ProviderResult<Option<protocol::SignatureHelp>> {
        Ok(self.signature_help(request))
    }
}

impl RenameProvider for Provider {
    fn rename(
        &self,
        _ctx: &Context,
        request: &RenameRequest,
    ) -> ProviderResult<Option<protocol::WorkspaceEdit>> {
        self.rename_symbol(request)
    }
}

impl DocumentSymbolProvider for Provider {
    fn get_document_symbols(
        &self,
        ctx: &Context,
        request: &DocumentSymbolRequest,
    ) -> ProviderResult<Vec<protocol::DocumentSymbol>> {
        self.document_symbols(ctx, &request.document)
    }
}

impl DocumentHighlightProvider for Provider {
    fn get_document_highlights(
        &self,
        ctx: &Context,
        request: &DocumentHighlightRequest,
    ) -> ProviderResult<Vec<protocol::DocumentHighlight>> {
        self.document_highlights(ctx, request)
    }
}
