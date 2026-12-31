//! Completion for framework domains backed by their own indexes: console,
//! Doctrine, events, Messenger, environment variables, assets, validation
//! constraints, feature flags, DAL, system config, theme config, Symfony
//! configuration, HTTP status constants and HttpClient options.

mod console;
mod console_helper;
mod response_constant;
mod symfony_config;

#[cfg(test)]
mod tests;

pub use console::ConsoleCompletionProvider;
pub use console_helper::ConsoleHelperCompletionProvider;
pub use response_constant::ResponseConstantCompletionProvider;
pub use symfony_config::SymfonyConfigCompletionProvider;
pub(crate) use symfony_config::completes_option;

use swlsp_lsp_protocol as protocol;

/// The lowercase extension of `path`, including the leading dot.
pub(crate) use crate::completion::common::lower_ext;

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
