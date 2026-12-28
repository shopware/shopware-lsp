//! Helpers shared by several providers: PHP edits, structural text edits,
//! Twig string escaping and generator request decoding.

use serde::de::DeserializeOwned;
use serde_json::Value;
use swlsp_lsp::{BoxError, CodeActionRequest};
use swlsp_lsp_protocol::{self as protocol, CodeActionKind};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, SyntaxToken};

pub fn trim_backslashes(value: &str) -> &str {
    value.trim_matches('\\')
}

/// Byte offset of a node or token boundary.
pub fn start_of(node: &SyntaxNode) -> u32 {
    u32::from(node.text_range().start())
}

pub fn end_of(node: &SyntaxNode) -> u32 {
    u32::from(node.text_range().end())
}

pub fn token_start(token: &SyntaxToken) -> u32 {
    u32::from(token.text_range().start())
}

pub fn token_end(token: &SyntaxToken) -> u32 {
    u32::from(token.text_range().end())
}

pub fn trimmed_start(node: &SyntaxNode) -> u32 {
    u32::from(node.range_trimmed_trivia().start())
}

pub fn trimmed_end(node: &SyntaxNode) -> u32 {
    u32::from(node.range_trimmed_trivia().end())
}

/// The direct child tokens of `node`.
pub fn child_tokens(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> + use<> {
    node.children_with_tokens()
        .filter_map(|element| element.into_token())
}

/// The source of the request document (empty without a document).
pub fn request_source(request: &CodeActionRequest) -> &str {
    request.source()
}

/// Converts byte offsets to a UTF-16 protocol range.
pub fn offset_range(request: &CodeActionRequest, start: u32, end: u32) -> protocol::Range {
    let Some(line_index) = request.line_index() else {
        return protocol::Range::default();
    };
    let (start_line, start_character) = line_index.position_utf16(start);
    let (end_line, end_character) = line_index.position_utf16(end);
    protocol::Range {
        start: protocol::Position {
            line: start_line,
            character: start_character,
        },
        end: protocol::Position {
            line: end_line,
            character: end_character,
        },
    }
}

pub fn text_edit(
    request: &CodeActionRequest,
    start: u32,
    end: u32,
    new_text: impl Into<String>,
) -> protocol::TextEdit {
    protocol::TextEdit::new(offset_range(request, start, end), new_text)
}

pub fn php_class_short_name(class_name: &str) -> &str {
    let class_name = trim_backslashes(class_name);
    match class_name.rfind('\\') {
        Some(separator) => &class_name[separator + 1..],
        None => class_name,
    }
}

/// The request document's file path, or
/// its URI when it is not a file URI.
pub fn request_document_path(request: &CodeActionRequest) -> String {
    let Some(document) = request.document.as_ref() else {
        return String::new();
    };
    swlsp_uriutil::path(&document.uri).unwrap_or_else(|_| document.uri.clone())
}

pub fn escape_php_single_quoted(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\'', "\\'")
}

pub fn escape_twig_single_quoted(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\'', "\\'")
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhpSourceReplacement {
    pub start: u32,
    pub end: u32,
    pub text: String,
}

/// Applies non-overlapping replacements
/// back to front; `None` on an invalid or overlapping replacement.
pub fn apply_php_source_replacements(
    source: &str,
    replacements: &mut [PhpSourceReplacement],
) -> Option<String> {
    replacements.sort_by(|left, right| {
        right
            .start
            .cmp(&left.start)
            .then_with(|| right.end.cmp(&left.end))
    });
    let mut source = source.to_owned();
    let mut boundary = source.len() as u32;
    for replacement in replacements.iter() {
        if replacement.start > replacement.end
            || replacement.end as usize > source.len()
            || replacement.end > boundary
        {
            return None;
        }
        source.replace_range(
            replacement.start as usize..replacement.end as usize,
            &replacement.text,
        );
        boundary = replacement.start;
    }
    Some(source)
}

pub fn is_administration_twig_path(file_path: &str) -> bool {
    let normalized = swlsp_uriutil::filepath::to_slash(&swlsp_uriutil::filepath::clean(file_path));
    normalized.ends_with(".twig") && normalized.contains("/Resources/app/administration/src/")
}

/// A Vue single file component of an Administration.
pub fn is_administration_vue_path(file_path: &str) -> bool {
    let normalized = swlsp_uriutil::filepath::to_slash(&swlsp_uriutil::filepath::clean(file_path));
    normalized.ends_with(".vue") && normalized.contains("/Resources/app/administration/src/")
}

pub fn decode_generator_request<T: DeserializeOwned>(raw: Option<&Value>) -> Result<T, BoxError> {
    let Some(raw) = raw else {
        return Err("missing generator request".into());
    };
    serde_json::from_value(raw.clone())
        .map_err(|error| format!("invalid generator request: {error}").into())
}

/// The leading spaces and tabs of the line holding `offset`.
pub fn indentation_at(content: &[u8], offset: u32) -> String {
    let start = line_start_offset(content, offset) as usize;
    let mut end = start;
    while end < content.len() && matches!(content[end], b' ' | b'\t') {
        end += 1;
    }
    String::from_utf8_lossy(&content[start..end]).into_owned()
}

pub fn line_start_offset(content: &[u8], offset: u32) -> u32 {
    let mut offset = (offset as usize).min(content.len());
    while offset > 0 && content[offset - 1] != b'\n' {
        offset -= 1;
    }
    offset as u32
}

/// The offset of the last `delimiter` in
/// `node`, moved left over horizontal whitespace.
pub fn yaml_flow_closing_offset(node: Option<&SyntaxNode>, delimiter: u8) -> Option<u32> {
    let node = node?;
    let text = node.text().to_string();
    let bytes = text.as_bytes();
    let mut index = bytes.iter().rposition(|byte| *byte == delimiter)?;
    while index > 0 && (bytes[index - 1] == b' ' || bytes[index - 1] == b'\t') {
        index -= 1;
    }
    Some(start_of(node) + index as u32)
}

/// A code action that runs a client or server command.
pub fn command_action(
    title: &str,
    kind: CodeActionKind,
    command_title: &str,
    command: &str,
    arguments: Vec<Value>,
) -> protocol::CodeAction {
    protocol::CodeAction {
        title: title.to_owned(),
        kind: Some(kind),
        command: Some(protocol::CommandAction {
            title: command_title.to_owned(),
            command: command.to_owned(),
            arguments,
        }),
        ..protocol::CodeAction::default()
    }
}

/// Deserializes a JSON `null` as the field's default value.
pub fn nullable<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de> + Default,
{
    use serde::Deserialize as _;

    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Fixtures for the code action tests of the domain crates.
pub mod testing {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use swlsp_lsp::{
        BoxError, CodeActionRequest, Context, DocumentError, DocumentResolver, DocumentSnapshot,
        SyntaxContext, TextDocument, WorkspaceEditHost,
    };
    use swlsp_lsp_protocol as protocol;
    use swlsp_rewrite::WorkspacePlan;
    use swlsp_syntax::LineIndex;

    pub fn path_string(path: &std::path::Path) -> String {
        swlsp_uriutil::filepath::from_slash(&path.to_string_lossy())
    }

    /// A code-action request whose selection spans the byte offsets
    /// `start..end`; the syntax context is taken at `start` (like the server).
    pub fn request_at(uri: &str, source: &str, start: u32, end: u32) -> CodeActionRequest {
        request_for_document(Arc::new(TextDocument::new(uri, source, 1)), start, end)
    }

    pub fn request_for_document(
        document: Arc<TextDocument>,
        start: u32,
        end: u32,
    ) -> CodeActionRequest {
        let (start_line, start_character) = document.line_index().position_utf16(start);
        let (end_line, end_character) = document.line_index().position_utf16(end);
        request_for_range(
            document,
            protocol::Range {
                start: protocol::Position {
                    line: start_line,
                    character: start_character,
                },
                end: protocol::Position {
                    line: end_line,
                    character: end_character,
                },
            },
        )
    }

    pub fn request_for_range(
        document: Arc<TextDocument>,
        range: protocol::Range,
    ) -> CodeActionRequest {
        let uri = document.uri.clone();
        let syntax = SyntaxContext::new(document, range.start.line, range.start.character);
        CodeActionRequest {
            params: protocol::CodeActionParams {
                text_document: protocol::TextDocumentIdentifier { uri },
                range,
                context: protocol::CodeActionContext::default(),
            },
            syntax,
        }
    }

    /// The edits of `edit` that target `uri`, from `changes` or
    /// `documentChanges`.
    pub fn edits_for_uri(edit: &protocol::WorkspaceEdit, uri: &str) -> Vec<protocol::TextEdit> {
        let mut result: Vec<protocol::TextEdit> =
            edit.changes.get(uri).cloned().unwrap_or_default();
        for change in &edit.document_changes {
            if change
                .text_document
                .as_ref()
                .is_some_and(|document| document.uri == uri)
            {
                result.extend(change.edits.iter().cloned());
            }
        }
        result
    }

    /// Applies the action's edits for `uri` back to
    /// front.
    pub fn apply_code_action_edit(
        source: &str,
        action: &protocol::CodeAction,
        uri: &str,
    ) -> String {
        let edit = action.edit.as_ref().expect("action edit");
        let edits = edits_for_uri(edit, uri);
        assert!(!edits.is_empty(), "no edits for {uri}");
        apply_text_edits(source, &edits)
    }

    pub fn apply_text_edits(source: &str, edits: &[protocol::TextEdit]) -> String {
        let line_index = LineIndex::new(source.to_owned());
        let mut offsets: Vec<(u32, u32, &str)> = edits
            .iter()
            .map(|edit| {
                (
                    line_index.offset_utf16(edit.range.start.line, edit.range.start.character),
                    line_index.offset_utf16(edit.range.end.line, edit.range.end.character),
                    edit.new_text.as_str(),
                )
            })
            .collect();
        offsets.sort_by(|left, right| {
            if left.0 == right.0 {
                right.1.cmp(&left.1)
            } else {
                right.0.cmp(&left.0)
            }
        });
        let mut updated = source.to_owned();
        for (start, end, text) in offsets {
            assert!(start <= end);
            assert!(end as usize <= updated.len());
            updated.replace_range(start as usize..end as usize, text);
        }
        updated
    }

    /// Writes the edit to disk.
    pub fn apply_generated_workspace_edit(edit: &protocol::WorkspaceEdit) {
        for change in &edit.document_changes {
            if change.kind == "create" {
                let path = swlsp_uriutil::path(&change.uri).unwrap();
                std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
                std::fs::write(&path, "").unwrap();
                continue;
            }
            let document = change.text_document.as_ref().expect("text document");
            let path = swlsp_uriutil::path(&document.uri).unwrap();
            let source = std::fs::read_to_string(&path).unwrap();
            let updated = apply_text_edits(&source, &change.edits);
            std::fs::write(&path, updated).unwrap();
        }
    }

    /// Resolves registered snapshots, then disk.
    #[derive(Default)]
    pub struct GenerationTestHost {
        pub snapshots: HashMap<String, DocumentSnapshot>,
        pub plan: Mutex<Option<WorkspacePlan>>,
    }

    impl DocumentResolver for GenerationTestHost {
        fn resolve_document(
            &self,
            _ctx: &Context,
            uri: &str,
        ) -> Result<DocumentSnapshot, BoxError> {
            if let Some(snapshot) = self.snapshots.get(uri) {
                return Ok(snapshot.clone());
            }
            let path = swlsp_uriutil::path(uri)?;
            let source = std::fs::read_to_string(&path).map_err(|source| {
                Box::new(DocumentError::Read {
                    uri: uri.to_owned(),
                    source,
                }) as BoxError
            })?;
            Ok(DocumentSnapshot {
                document: Arc::new(TextDocument::new(uri, &source, 0)),
                version: None,
            })
        }
    }

    impl WorkspaceEditHost for GenerationTestHost {
        fn workspace_edit(
            &self,
            _ctx: &Context,
            plan: &WorkspacePlan,
        ) -> Result<protocol::WorkspaceEdit, BoxError> {
            *self.plan.lock().unwrap() = Some(plan.clone());
            Ok(swlsp_lsp::compile_workspace_edit(plan)?)
        }
    }

    pub fn snapshot(uri: &str, source: &str, version: i32) -> DocumentSnapshot {
        DocumentSnapshot {
            document: Arc::new(TextDocument::new(uri, source, version)),
            version: Some(version),
        }
    }
}
