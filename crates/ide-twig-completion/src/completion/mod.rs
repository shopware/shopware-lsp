//! Completion providers: PHP, Twig,
//! Administration JS/Vue, YAML/XML configuration, SCSS, snippets, routes,
//! services and the other framework domains.
//!
//! Every provider implements [`swlsp_lsp::CompletionProvider`], rejects
//! unsupported contexts itself and returns deterministic items (stable
//! labels, kinds, sort/filter text, text edits, data and commands).
//! Ranges are computed as byte offsets and converted to UTF-16 only through
//! [`common::protocol_range`].

mod component;
mod twig;

pub use component::*;
pub use twig::*;
// What the completion providers of all domains share.
#[allow(unused_imports)]
pub(crate) use swlsp_ide_php_support::completion::*;

/// The completion detail of a component prop: its type and live/writable
/// marker.
pub(crate) fn component_prop_detail(prop: &swlsp_twigcomponent::Prop) -> String {
    let suffix = if prop.live && prop.writable {
        "writable live prop"
    } else if prop.live {
        "live prop"
    } else {
        ""
    };
    if prop.ty.is_empty() {
        return suffix.to_string();
    }
    if suffix.is_empty() {
        return prop.ty.clone();
    }
    format!("{} • {}", prop.ty, suffix)
}
