//! Options as Markdown, for hovers and completion.

use std::fmt::Write as _;

use crate::option::{ConfigOption, NodeKind};

/// More values than this say little in a hover.
const MAX_VALUES: usize = 20;

/// What `option` is for, its default, the `values` to choose from and its
/// deprecation. Empty when the bundle says nothing about it.
pub fn option_markdown(option: &ConfigOption, values: &[String]) -> String {
    let mut parts = Vec::new();
    if let Some(deprecation) = &option.deprecation {
        parts.push(format!("**Deprecated:** {}", deprecation.text()));
    }
    if !option.info.is_empty() {
        parts.push(option.info.clone());
    }
    let mut facts = String::new();
    if option.required {
        facts.push_str("- Required\n");
    }
    if let Some(default) = &option.default {
        let _ = writeln!(facts, "- Default: {}", code(default.as_str()));
    }
    if option.kind == NodeKind::Enum && !values.is_empty() {
        let shown: Vec<String> = values
            .iter()
            .take(MAX_VALUES)
            .map(|value| code(value))
            .collect();
        let more = if values.len() > MAX_VALUES {
            ", …"
        } else {
            ""
        };
        let _ = writeln!(facts, "- Values: {}{more}", shown.join(", "));
    }
    if !facts.is_empty() {
        parts.push(facts.trim_end().to_owned());
    }
    parts.join("\n\n")
}

/// Inline code, also around a text with backticks.
fn code(text: &str) -> String {
    if text.contains('`') {
        format!("`` {text} ``")
    } else {
        format!("`{text}`")
    }
}
