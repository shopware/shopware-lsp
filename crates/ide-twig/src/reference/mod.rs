//! Find-references providers.
//!
//! Providers holding a PHP index derive the request's memoized PHP semantic
//! state with [`php_context`] for PHP documents.

mod live_component_event;
mod twig_component;
mod twig_constant;
mod twig_macro;
mod twig_php;
mod twig_template;

pub use live_component_event::LiveComponentEventReferenceProvider;
pub use twig_component::TwigComponentReferenceProvider;
pub use twig_constant::TwigConstantReferenceProvider;
pub use twig_macro::TwigMacroReferenceProvider;
pub use twig_php::TwigPhpReferenceProvider;
pub use twig_template::TwigTemplateReferenceProvider;
// What the reference providers of all domains share.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::reference::*;
pub(crate) use swlsp_ide_php_support::reference::*;

/// Persisted byte ranges use the same source as the live reference lookup.
fn template_location(
    index: &swlsp_twig::TwigIndexer,
    files: &mut FileLines,
    path: &str,
    range: swlsp_syntax::TextRange,
) -> Option<swlsp_lsp_protocol::Location> {
    if let Some(tree) = index.open_template(path) {
        let lines = swlsp_syntax::LineIndex::new(tree.source_arc().clone());
        return Some(swlsp_lsp_protocol::Location {
            uri: swlsp_uriutil::file_uri(path),
            range: swlsp_lsp::protocol_range(&lines, range),
        });
    }
    files.location(path, range)
}

#[cfg(test)]
mod tests;
