//! Paths in `@import`, `@use`, `@forward` and `meta.load-css`.

use std::collections::BTreeMap;
use std::path::Path;

use swlsp_lsp::{CompletionProvider, CompletionRequest, Context};
use swlsp_lsp_protocol as protocol;
use swlsp_syntax::{TextRange, TextSize};
use swlsp_uriutil::filepath;

use crate::completion::common::{lower_ext, protocol_range, text_edit};
use crate::completion::component_util::kind;
use crate::imports::{aliases, import_string_at, join, search_directories};

/// Completes the next part of an import path: the stylesheets and directories
/// it can lead to, and the aliases of the build.
pub struct ImportCompletionProvider {
    project_root: String,
}

impl ImportCompletionProvider {
    pub fn new(project_root: impl Into<String>) -> Self {
        Self {
            project_root: project_root.into(),
        }
    }
}

impl CompletionProvider for ImportCompletionProvider {
    fn get_completions(
        &self,
        ctx: &Context,
        request: &CompletionRequest,
    ) -> Vec<protocol::CompletionItem> {
        let (Some(root), Some(lines)) = (&request.root, request.line_index()) else {
            return Vec::new();
        };
        let Ok(path) = swlsp_uriutil::path(&request.params.text_document.uri) else {
            return Vec::new();
        };
        if !matches!(lower_ext(&path).as_str(), ".scss" | ".vue") {
            return Vec::new();
        }
        let position = request.params.position;
        let offset = lines.offset_utf16(position.line, position.character);
        let Some((_, token)) = import_string_at(root, offset) else {
            return Vec::new();
        };
        let start = u32::from(token.text_range().start());
        let text = token.text();
        let Some((before, after)) = offset
            .checked_sub(start)
            .and_then(|cursor| text.split_at_checked(cursor as usize))
        else {
            return Vec::new();
        };
        // Behind the opening quote, and not behind the closing one.
        let Some(typed) = before.get(1..) else {
            return Vec::new();
        };
        if typed.contains(['"', '\'', '\n', ':']) || typed.contains("#{") || typed.starts_with('/')
        {
            return Vec::new();
        }
        let prefix = typed.rfind('/').map_or("", |slash| &typed[..=slash]);
        // The part around the cursor is replaced, what follows it stays.
        let rest = after
            .find(['/', '"', '\'', '\r', '\n', ' ', ';'])
            .unwrap_or(after.len());
        let range = protocol_range(
            TextRange::new(
                TextSize::from(start + 1 + prefix.len() as u32),
                TextSize::from(offset + rest as u32),
            ),
            lines,
        );
        let in_middle = after[rest..].starts_with('/');

        // A directory is offered beside a stylesheet of the same name.
        let mut offered: BTreeMap<(String, Entry), String> = BTreeMap::new();
        for directory in search_directories(&self.project_root, &path, prefix) {
            if ctx.is_cancelled() {
                return Vec::new();
            }
            for (key, file) in entries(&directory, &path) {
                offered.entry(key).or_insert(file);
            }
        }
        if prefix.is_empty() {
            offered.extend(
                aliases(&self.project_root, &path)
                    .into_iter()
                    .map(|alias| ((alias.name, Entry::Directory), String::new())),
            );
        }
        offered
            .into_iter()
            .map(|((name, entry), file)| {
                let (item_kind, label) = match entry {
                    Entry::Stylesheet => (protocol::CompletionItemKind::FILE, name.clone()),
                    Entry::Directory => (protocol::CompletionItemKind::FOLDER, format!("{name}/")),
                };
                let inserted = if in_middle { name } else { label.clone() };
                protocol::CompletionItem {
                    label,
                    detail: file,
                    kind: kind(item_kind),
                    text_edit: Some(text_edit(range, inserted)),
                    ..Default::default()
                }
            })
            .collect()
    }

    fn trigger_characters(&self) -> Vec<String> {
        ["/", "~", "'", "\""].map(String::from).to_vec()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Entry {
    Stylesheet,
    Directory,
}

/// What an import can name in `directory`, other than the stylesheet at
/// `path` itself, with the file name of a stylesheet. A partial is named
/// without its underscore.
fn entries(directory: &str, path: &str) -> Vec<((String, Entry), String)> {
    let Ok(children) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    children
        .flatten()
        .filter_map(|child| {
            let file = child.file_name().into_string().ok()?;
            if file.starts_with('.') || file == "node_modules" {
                return None;
            }
            let full = join(directory, &file);
            // Follows links, which plugins and packages often are.
            if Path::new(&full).is_dir() {
                return Some(((file, Entry::Directory), String::new()));
            }
            let name = file.strip_suffix(".scss")?;
            let name = name.strip_prefix('_').unwrap_or(name).to_owned();
            (!filepath::same_path(&full, path)).then_some(((name, Entry::Stylesheet), file))
        })
        .collect()
}
