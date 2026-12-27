//! Completion providers of the Symfony components domain.

mod asset;
mod doctrine;
mod environment;
mod event;
mod http_client;
mod messenger;
mod validation;

#[cfg(test)]
mod tests;

pub use asset::AssetCompletionProvider;
pub use doctrine::DoctrineCompletionProvider;
pub use environment::EnvironmentCompletionProvider;
pub use event::EventCompletionProvider;
pub use http_client::HttpClientCompletionProvider;
pub use messenger::MessengerCompletionProvider;
pub use validation::ValidationCompletionProvider;

#[allow(unused_imports)]
pub(crate) use swlsp_ide_php_support::completion::*;

use swlsp_lsp_protocol as protocol;

/// The lowercase extension of `path`, including the leading dot.
pub(crate) use swlsp_ide::completion::common::lower_ext;

pub(crate) fn markdown(value: impl Into<String>) -> protocol::MarkupContent {
    protocol::MarkupContent {
        kind: protocol::MarkupKind::Markdown,
        value: value.into(),
    }
}

pub(crate) fn item(
    label: impl Into<String>,
    kind: protocol::CompletionItemKind,
    detail: impl Into<String>,
) -> protocol::CompletionItem {
    protocol::CompletionItem {
        label: label.into(),
        kind: Some(kind),
        detail: detail.into(),
        ..Default::default()
    }
}

pub(crate) fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}
