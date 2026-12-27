//! Hover providers.
//!
//! Every provider builds Markdown from byte ranges and converts byte
//! ranges to UTF-16 positions only when building the protocol range.

pub(crate) use swlsp_parser_js::query::string_content_range as js_string_content_range;
pub(crate) use swlsp_parser_twig::query::string_content_range as twig_string_content_range;
mod dal;
mod snippet;

pub use dal::DalHoverProvider;
pub use snippet::{SnippetHoverProvider, extract_locale_from_path};
// What the hover providers of all domains share.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::hover::*;

#[cfg(test)]
mod tests;
