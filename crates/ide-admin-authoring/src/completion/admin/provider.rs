//! The Administration completion provider: routes a request to the Twig or
//! JavaScript completion source.

use std::sync::Arc;

use swlsp_admin::AdminComponentIndexer;
use swlsp_language::LanguageId;
use swlsp_lsp::{CompletionProvider, CompletionRequest, Context, effective_syntax_language};
use swlsp_lsp_protocol as protocol;
use swlsp_syntax::{SyntaxNodeExt, TextSize};

use swlsp_textutil::lowercase;

use super::scope::admin_completion_offset;

/// Completions for Shopware Administration Vue components.
#[derive(Clone, Default)]
pub struct AdminCompletionProvider {
    pub(super) index: Option<Arc<AdminComponentIndexer>>,
}

impl AdminCompletionProvider {
    pub fn new(index: Arc<AdminComponentIndexer>) -> Self {
        Self { index: Some(index) }
    }
}

impl CompletionProvider for AdminCompletionProvider {
    fn get_completions(
        &self,
        _ctx: &Context,
        request: &CompletionRequest,
    ) -> Vec<protocol::CompletionItem> {
        let request = &at_typed_text(request);
        let uri = request.params.text_document.uri.as_str();
        let ext = lowercase(swlsp_uriutil::filepath::ext(uri));
        let language_at_cursor = effective_syntax_language(request.language, request.node.as_ref());

        if ext == ".js"
            || ext == ".ts"
            || ext == ".vue" && language_at_cursor == Some(LanguageId::JavaScript)
        {
            if request.node.is_none() {
                return Vec::new();
            }
            return self.js_completions(request);
        }

        if (ext == ".twig" || ext == ".vue" && language_at_cursor == Some(LanguageId::Twig))
            && request.node.is_some()
            && uri.contains("Resources/app/administration")
        {
            return self.twig_completions(request);
        }
        Vec::new()
    }

    fn trigger_characters(&self) -> Vec<String> {
        ["'", "\"", "<", " ", "#", ".", "-"]
            .into_iter()
            .map(String::from)
            .collect()
    }
}

/// `request` with the node and token left of the cursor.
///
/// A completion continues the text in front of the cursor, but the generic
/// syntax context holds what follows it: in `this.|;` that is the semicolon,
/// and in `<template #|>` the bracket that closes the tag.
fn at_typed_text(request: &CompletionRequest) -> CompletionRequest {
    let mut request = request.clone();
    let typed = admin_completion_offset(&request).and_then(|offset| offset.checked_sub(1));
    if let (Some(typed), Some(root)) = (typed, request.root.clone()) {
        let typed = TextSize::from(typed);
        if let Some(node) = root.node_at(typed) {
            request.syntax.token = root.token_at(typed);
            request.syntax.node = Some(node);
        }
    }
    request
}
