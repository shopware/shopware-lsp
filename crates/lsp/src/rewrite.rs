//! Conversion of byte-oriented [`swlsp_rewrite::WorkspacePlan`] values to
//! LSP UTF-16 [`protocol::WorkspaceEdit`] values.

use swlsp_lsp_protocol as protocol;
use swlsp_rewrite::{Result, WorkspacePlan};
use swlsp_syntax::{LineIndex, TextRange};

/// Compiles `plan` to an LSP workspace edit: creates first, then document
/// edits, then deletes. Every operation is emitted as an ordered
/// `documentChanges` entry; `changes` stays empty.
pub fn compile_workspace_edit(plan: &WorkspacePlan) -> Result<protocol::WorkspaceEdit> {
    let compiled_documents = plan.compile()?;
    let mut result = protocol::WorkspaceEdit::default();
    for created in &plan.creates {
        result.document_changes.push(resource_change(
            protocol::CREATE_FILE_OPERATION,
            &created.uri,
        ));
        if !created.content.is_empty() {
            result.document_changes.push(text_document_change(
                &created.uri,
                None,
                vec![protocol::TextEdit::new(
                    protocol::Range::default(),
                    created.content.clone(),
                )],
            ));
        }
    }
    for document in compiled_documents {
        let owned;
        let line_index = match document.line_index {
            Some(index) => index,
            None => {
                owned = LineIndex::new(document.source.clone());
                &owned
            }
        };
        let protocol_edits = document
            .edits
            .into_iter()
            .map(|edit| {
                protocol::TextEdit::new(protocol_range(line_index, edit.range), edit.new_text)
            })
            .collect();
        result.document_changes.push(text_document_change(
            document.uri,
            document.version,
            protocol_edits,
        ));
    }
    for deleted in &plan.deletes {
        result.document_changes.push(resource_change(
            protocol::DELETE_FILE_OPERATION,
            &deleted.uri,
        ));
    }
    Ok(result)
}

/// Converts a byte range to an LSP UTF-16 range.
pub fn protocol_range(line_index: &LineIndex, range: TextRange) -> protocol::Range {
    let (start_line, start_character) = line_index.position_utf16(range.start().into());
    let (end_line, end_character) = line_index.position_utf16(range.end().into());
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

/// A `documentChanges` text-document edit. `version` serializes as `null`
/// when absent, as LSP requires for versionless edits.
fn text_document_change(
    uri: &str,
    version: Option<i32>,
    edits: Vec<protocol::TextEdit>,
) -> protocol::DocumentChange {
    protocol::DocumentChange {
        text_document: Some(protocol::OptionalVersionedTextDocumentIdentifier {
            uri: uri.to_owned(),
            version,
        }),
        edits,
        ..protocol::DocumentChange::default()
    }
}

/// A `documentChanges` resource operation with default options.
fn resource_change(kind: &str, uri: &str) -> protocol::DocumentChange {
    protocol::DocumentChange {
        kind: kind.to_owned(),
        uri: uri.to_owned(),
        options: Some(protocol::ResourceOperationOptions::default()),
        ..protocol::DocumentChange::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swlsp_rewrite::{Builder, CreateFilePlan, DeleteFilePlan, DocumentPlan, RewriteError};

    fn range(start: u32, end: u32) -> TextRange {
        TextRange::new(start.into(), end.into())
    }

    #[test]
    fn workspace_plan_emits_versioned_utf16_document_edit() {
        let source = "emoji: 😀\n";
        let start = "emoji: ".len() as u32;
        let mut builder = Builder::new(source);
        builder
            .replace_range(range(start, start + "😀".len() as u32), "value")
            .unwrap();
        let edits = builder.finish().unwrap();
        let plan = WorkspacePlan {
            documents: vec![DocumentPlan::new(
                "file:///project/test.yaml",
                Some(7),
                source,
                edits,
            )],
            ..WorkspacePlan::default()
        };
        let edit = compile_workspace_edit(&plan).unwrap();
        assert_eq!(edit.document_changes.len(), 1);
        let change = &edit.document_changes[0];
        assert_eq!(change.text_document.as_ref().unwrap().version, Some(7));
        assert_eq!(change.edits[0].range.start.character, 7);
        assert_eq!(change.edits[0].range.end.character, 9);
    }

    #[test]
    fn workspace_plan_marshals_created_file_edit_with_null_version() {
        let plan = WorkspacePlan {
            creates: vec![CreateFilePlan {
                uri: "file:///project/Generated.php".into(),
                content: "<?php\n".into(),
            }],
            ..WorkspacePlan::default()
        };
        let edit = compile_workspace_edit(&plan).unwrap();
        let encoded = serde_json::to_value(&edit).unwrap();
        let changes = encoded["documentChanges"].as_array().unwrap();
        assert_eq!(changes.len(), 2);
        let text_document = changes[1]["textDocument"].as_object().unwrap();
        assert!(
            text_document.contains_key("version"),
            "unversioned LSP document edits must include version"
        );
        assert!(text_document["version"].is_null());
        assert_eq!(changes[0]["kind"], "create");
    }

    #[test]
    fn workspace_plan_emits_delete_after_created_content() {
        let plan = WorkspacePlan {
            creates: vec![CreateFilePlan {
                uri: "file:///project/services.yaml".into(),
                content: "services:\n".into(),
            }],
            deletes: vec![DeleteFilePlan {
                uri: "file:///project/services.xml".into(),
                version: Some(4),
                source: "<container/>".into(),
            }],
            ..WorkspacePlan::default()
        };
        let edit = compile_workspace_edit(&plan).unwrap();
        assert_eq!(edit.document_changes.len(), 3);
        assert_eq!(
            edit.document_changes[0].kind,
            protocol::CREATE_FILE_OPERATION
        );
        assert_eq!(edit.document_changes[1].edits[0].new_text, "services:\n");
        assert_eq!(
            edit.document_changes[2].kind,
            protocol::DELETE_FILE_OPERATION
        );
        assert_eq!(edit.document_changes[2].uri, "file:///project/services.xml");
        let options = edit.document_changes[2].options.unwrap();
        assert!(!options.recursive);
        assert!(!options.ignore_if_not_exists);
    }

    #[test]
    fn workspace_plan_rejects_duplicate_and_empty_documents() {
        let plan = WorkspacePlan {
            creates: vec![CreateFilePlan {
                uri: "file:///a".into(),
                content: String::new(),
            }],
            deletes: vec![DeleteFilePlan {
                uri: "file:///a".into(),
                ..DeleteFilePlan::default()
            }],
            ..WorkspacePlan::default()
        };
        assert_eq!(
            compile_workspace_edit(&plan).unwrap_err(),
            RewriteError::DuplicateDocument("file:///a".into())
        );
        let plan = WorkspacePlan {
            creates: vec![CreateFilePlan::default()],
            ..WorkspacePlan::default()
        };
        assert!(matches!(
            compile_workspace_edit(&plan).unwrap_err(),
            RewriteError::EmptyUri { .. }
        ));
    }

    fn representative_plan() -> WorkspacePlan {
        let source = "a😀b\nline two\n";
        let mut builder = Builder::new(source);
        builder.insert(0, "<").unwrap();
        builder
            .replace_range(range(1, 1 + "😀".len() as u32), "\"x\"")
            .unwrap();
        let second_line = source.find("two").unwrap() as u32;
        builder
            .replace_range(range(second_line, second_line + 3), "")
            .unwrap();
        let versioned = builder.finish().unwrap();

        let mut builder = Builder::new("plain");
        builder.replace_range(range(0, 5), "edited").unwrap();
        let versionless = builder.finish().unwrap();

        WorkspacePlan {
            creates: vec![
                CreateFilePlan {
                    uri: "file:///project/New.php".into(),
                    content: "<?php\n".into(),
                },
                CreateFilePlan {
                    uri: "file:///project/empty.txt".into(),
                    content: String::new(),
                },
            ],
            documents: vec![
                DocumentPlan::new("file:///project/a.twig", Some(12), source, versioned),
                DocumentPlan::new("file:///project/b.yaml", None, "plain", versionless),
            ],
            deletes: vec![DeleteFilePlan {
                uri: "file:///project/old.xml".into(),
                version: Some(2),
                source: "<x/>".into(),
            }],
        }
    }

    /// Golden JSON recorded from the former path. The JSON sent to clients,
    /// the CLI and MCP must stay byte-identical.
    const REPRESENTATIVE_PLAN_JSON: &str = concat!(
        r#"{"documentChanges":["#,
        r#"{"kind":"create","uri":"file:///project/New.php","options":{}},"#,
        r#"{"textDocument":{"uri":"file:///project/New.php","version":null},"edits":[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},"newText":"<?php\n"}]},"#,
        r#"{"kind":"create","uri":"file:///project/empty.txt","options":{}},"#,
        r#"{"textDocument":{"uri":"file:///project/a.twig","version":12},"edits":[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},"newText":"<"},{"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":3}},"newText":"\"x\""},{"range":{"start":{"line":1,"character":5},"end":{"line":1,"character":8}},"newText":""}]},"#,
        r#"{"textDocument":{"uri":"file:///project/b.yaml","version":null},"edits":[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":5}},"newText":"edited"}]},"#,
        r#"{"kind":"delete","uri":"file:///project/old.xml","options":{}}"#,
        r#"]}"#,
    );

    #[test]
    fn workspace_plan_serializes_byte_identical_protocol_json() {
        let edit = compile_workspace_edit(&representative_plan()).unwrap();
        assert_eq!(
            serde_json::to_string(&edit).unwrap(),
            REPRESENTATIVE_PLAN_JSON
        );
    }
}
