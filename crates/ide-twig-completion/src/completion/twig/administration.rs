//! Twig completion in Administration templates.
//!
//! Twig.js renders them in the browser and Shopware removes its `{{ }}` output,
//! which belongs to Vue. The functions, filters, tags and variables that PHP
//! registers do not exist there.

use swlsp_lsp::CompletionRequest;
use swlsp_lsp_protocol as protocol;
use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax::TWIG_VAR;

use super::completion::TwigCompletionProvider;

/// Whether the request is in a template of an Administration component. The
/// product export templates between them, such as `body.xml.twig`, are rendered
/// by PHP.
pub(crate) fn is_administration_twig(request: &CompletionRequest) -> bool {
    let uri = &request.params.text_document.uri;
    if !uri.contains("/Resources/app/administration/") {
        return false;
    }
    let name = uri.rsplit('/').next().unwrap_or_default();
    let mut extensions = name.split('.').rev();
    extensions.next();
    let format = extensions.next().unwrap_or_default();
    extensions.next().is_none() || format.eq_ignore_ascii_case("html")
}

impl TwigCompletionProvider {
    /// Tests and operators for `{% if %}` and the other tags of Twig.js.
    pub(crate) fn administration_completions(
        &self,
        request: &CompletionRequest,
    ) -> Vec<protocol::CompletionItem> {
        let in_output = request
            .node
            .as_ref()
            .is_some_and(|node| twigquery::closest_node_of_kind(node, &[TWIG_VAR]).is_some());
        if in_output {
            return Vec::new();
        }
        self.twig_test_completions(request)
            .or_else(|| self.twig_operator_completions(request))
            .unwrap_or_default()
    }
}
