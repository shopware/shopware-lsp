//! Completion and go to definition in `@admin-api-client`, the comment that
//! names the controllers of a service; see [`super::client`].

use std::collections::BTreeMap;
use std::sync::Arc;

use swlsp_admin::is_api_request_file;
use swlsp_lsp::{
    CompletionProvider, CompletionRequest, Context, DefinitionRequest, GotoDefinitionProvider,
    TextDocument,
};
use swlsp_lsp_protocol::{self as protocol, CompletionItemKind};
use swlsp_php::PhpIndex;
use swlsp_symfony::RouteIndexer;
use swlsp_syntax::LineIndex;

use super::client::{CLIENT_TAG, client_tags};

pub struct ClientTagProvider {
    php: Option<PhpIndex>,
    routes: Arc<RouteIndexer>,
}

impl ClientTagProvider {
    pub fn new(php: Option<PhpIndex>, routes: Arc<RouteIndexer>) -> Self {
        Self { php, routes }
    }

    /// The classes with a route below `/api/`, with the file of each.
    fn controllers(&self) -> BTreeMap<String, String> {
        let Ok(routes) = self.routes.get_routes_view() else {
            return BTreeMap::new();
        };
        routes
            .iter()
            .filter(|route| route.path.starts_with("/api/"))
            .filter_map(|route| {
                let (class, _) = route.controller.split_once("::")?;
                let class = class.trim_start_matches('\\');
                class
                    .contains('\\')
                    .then(|| (class.to_owned(), route.file_path.clone()))
            })
            .collect()
    }
}

/// The text of a comment from the last line break to `offset`; `None`
/// outside of comments.
fn comment_line(document: &TextDocument, offset: usize) -> Option<&str> {
    let root = document.root()?;
    let source = document.source();
    let inside = root
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind().is_trivia())
        .any(|token| {
            let text = token.text();
            let start = usize::from(token.text_range().start());
            let end = usize::from(token.text_range().end());
            start < offset
                && (text.starts_with("//") && offset <= end
                    || text.starts_with("/*") && offset + 2 <= end)
        });
    let before = source.get(..offset)?;
    inside.then(|| &before[before.rfind('\n').map_or(0, |index| index + 1)..])
}

impl CompletionProvider for ClientTagProvider {
    fn get_completions(
        &self,
        ctx: &Context,
        request: &CompletionRequest,
    ) -> Vec<protocol::CompletionItem> {
        let Some(document) = request.document.as_ref() else {
            return Vec::new();
        };
        if !is_api_request_file(&document.uri) {
            return Vec::new();
        }
        let lines = document.line_index();
        let position = request.params.position;
        let offset = lines.offset_utf16(position.line, position.character) as usize;
        let Some(line) = comment_line(document, offset) else {
            return Vec::new();
        };
        let word = line
            .rfind(char::is_whitespace)
            .map_or(line, |index| line[index..].trim_start());
        let word = word.trim_start_matches(['/', '*']);
        let edit = |text: String| {
            Some(protocol::TextEdit {
                range: range(
                    lines,
                    offset - word.len(),
                    word_end(document.source(), offset),
                ),
                new_text: text,
                ..Default::default()
            })
        };
        let before = line[..line.len() - word.len()].trim_end();
        if !before.ends_with(CLIENT_TAG) {
            if !word.starts_with('@') || !CLIENT_TAG.starts_with(word) {
                return Vec::new();
            }
            return vec![protocol::CompletionItem {
                label: CLIENT_TAG.to_owned(),
                kind: Some(CompletionItemKind::KEYWORD),
                detail: "Generate this API service from a PHP controller".to_owned(),
                // Without a space: typing it opens the list of controllers.
                text_edit: edit(CLIENT_TAG.to_owned()),
                ..Default::default()
            }];
        }
        let named: Vec<String> = document
            .root()
            .map(|root| client_tags(&root, document.source()))
            .unwrap_or_default()
            .into_iter()
            .filter(|tag| {
                // The one that is being written stays on offer.
                !(usize::from(tag.range.start()) <= offset
                    && offset <= usize::from(tag.range.end()))
            })
            .map(|tag| tag.controller)
            .collect();
        let path = swlsp_uriutil::path(&document.uri)
            .unwrap_or_default()
            .replace('\\', "/");
        let bundle = path
            .split_once("Resources/app/administration")
            .map_or("", |(bundle, _)| bundle);
        let mut items = Vec::new();
        for (class, file) in self.controllers() {
            if ctx.is_cancelled() {
                return Vec::new();
            }
            if named.iter().any(|name| name.eq_ignore_ascii_case(&class)) {
                continue;
            }
            let (namespace, name) = class.rsplit_once('\\').unwrap_or(("", &class));
            // The controllers of the same bundle first.
            let own = !bundle.is_empty() && file.replace('\\', "/").starts_with(bundle);
            items.push(protocol::CompletionItem {
                label: name.to_owned(),
                kind: Some(CompletionItemKind::CLASS),
                detail: namespace.to_owned(),
                filter_text: format!("{name} {class}"),
                sort_text: format!("{} {name} {class}", if own { 0 } else { 1 }),
                text_edit: edit(class.clone()),
                ..Default::default()
            });
        }
        items
    }

    fn trigger_characters(&self) -> Vec<String> {
        ["@", " ", "\\"].map(String::from).to_vec()
    }
}

/// The end of the class name around `offset`.
fn word_end(source: &str, offset: usize) -> usize {
    source[offset..]
        .find(|character: char| {
            !(character.is_alphanumeric() || character == '_' || character == '\\')
        })
        .map_or(source.len(), |length| offset + length)
}

fn range(lines: &LineIndex, start: usize, end: usize) -> protocol::Range {
    let position = |offset: usize| {
        let (line, character) = lines.position_utf16(offset as u32);
        protocol::Position { line, character }
    };
    protocol::Range {
        start: position(start),
        end: position(end),
    }
}

impl GotoDefinitionProvider for ClientTagProvider {
    fn get_definition(&self, _: &Context, request: &DefinitionRequest) -> Vec<protocol::Location> {
        let (Some(document), Some(php)) = (request.document.as_ref(), &self.php) else {
            return Vec::new();
        };
        if !is_api_request_file(&document.uri) || !document.source().contains(CLIENT_TAG) {
            return Vec::new();
        }
        let position = request.params.position;
        let offset = document
            .line_index()
            .offset_utf16(position.line, position.character);
        let Some(root) = document.root() else {
            return Vec::new();
        };
        client_tags(&root, document.source())
            .into_iter()
            .filter(|tag| {
                u32::from(tag.range.start()) <= offset && offset <= u32::from(tag.range.end())
            })
            .find_map(|tag| php.find_class(&tag.controller))
            .and_then(|class| {
                let source = std::fs::read_to_string(&*class.path).ok()?;
                let lines = LineIndex::new(source);
                Some(protocol::Location {
                    uri: swlsp_uriutil::file_uri(&class.path),
                    range: range(
                        &lines,
                        class.selection_range.start().into(),
                        class.selection_range.end().into(),
                    ),
                })
            })
            .into_iter()
            .collect()
    }
}
