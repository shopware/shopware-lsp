//! Plan PHP edits before the editor moves a PSR-4 file. The original URI
//! remains authoritative until the client applies the entire edit.
mod edits;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use swlsp_lsp::{Context, FileRenameProvider, FileRenameRequest, ProviderResult, TextDocument};
use swlsp_lsp_protocol::{TextEdit, WorkspaceEdit};
use swlsp_php::PhpIndex;
use swlsp_php_project::Model;
use swlsp_uriutil::{file_uri, filepath, path};

pub(crate) struct ClassMove(pub PhpIndex);

struct Move {
    old: String,
    new: String,
}

fn class_name(model: &Model, file: &Path) -> Option<String> {
    let dir = file.parent()?;
    let stem = file.file_stem()?.to_str()?;
    if file.extension()? != "php"
        || swlsp_parser_php::lexer::is_keyword(stem.as_bytes())
        || matches!(
            stem.to_ascii_lowercase().as_str(),
            "self"
                | "parent"
                | "static"
                | "int"
                | "string"
                | "bool"
                | "float"
                | "object"
                | "iterable"
                | "void"
                | "mixed"
                | "never"
                | "true"
                | "false"
                | "null"
        )
    {
        return None;
    }
    let mappings = model.psr4_mappings_for_directory(dir).ok()?;
    let mut matches = BTreeSet::new();
    for mapping in mappings {
        let Ok(relative) = dir.strip_prefix(&mapping.root) else {
            continue;
        };
        let mut name = mapping.namespace.trim_matches('\\').to_owned();
        for component in relative.iter() {
            if !name.is_empty() {
                name.push('\\')
            }
            name.push_str(component.to_str()?);
        }
        if !name.is_empty() {
            name.push('\\')
        }
        name.push_str(stem);
        matches.insert(name);
    }
    let name = matches.pop_first()?;
    if !matches.is_empty()
        || !name.contains('\\')
        || !name.split('\\').all(|part| {
            !part.is_empty()
                && part.bytes().enumerate().all(|(i, b)| {
                    b == b'_'
                        || b.is_ascii_alphabetic()
                        || b >= 128
                        || (i != 0 && b.is_ascii_digit())
                })
        })
    {
        return None;
    }
    Some(name)
}

fn owned(root: &Path, file: &Path) -> bool {
    file.strip_prefix(root).is_ok_and(|relative| {
        !relative.components().any(|part| {
            matches!(part, std::path::Component::ParentDir) || part.as_os_str() == "vendor"
        })
    })
}

impl FileRenameProvider for ClassMove {
    fn file_glob(&self) -> &'static str {
        "**/*.php"
    }

    fn will_rename_files(
        &self,
        ctx: &Context,
        request: &FileRenameRequest,
    ) -> ProviderResult<Option<WorkspaceEdit>> {
        ctx.check()?;
        let Some(model) = self.0.project() else {
            return Ok(None);
        };
        let [file] = request.params.files.as_slice() else {
            return Ok(None);
        };
        let (Ok(old), Ok(new)) = (path(&file.old_uri), path(&file.new_uri)) else {
            return Ok(None);
        };
        let old = filepath::clean(&old);
        let new = filepath::clean(&new);
        let root_clean = filepath::clean(&model.root.to_string_lossy());
        let root_path = Path::new(&root_clean);
        let (from, to) = (Path::new(&old), Path::new(&new));
        if !owned(root_path, from) || !owned(root_path, to) || to.symlink_metadata().is_ok() {
            return Ok(None);
        }
        let (Some(old_name), Some(new_name)) = (class_name(&model, from), class_name(&model, to))
        else {
            return Ok(None);
        };
        let change = Move {
            old: old_name,
            new: new_name,
        };
        let revision = self.0.revision();
        let snapshot = self.0.semantic_snapshot();
        if change.old.eq_ignore_ascii_case(&change.new)
            || !snapshot.class_views(&change.new).is_empty()
            || snapshot
                .class_views(&change.old)
                .iter()
                .any(|s| filepath::clean_cow(s.path()) != old)
        {
            return Ok(None);
        }
        let mut paths: BTreeSet<_> = self
            .0
            .class_usage_paths(&change.old)?
            .into_iter()
            .map(|p| filepath::clean(&p))
            .collect();
        paths.insert(old.clone());
        let mut open = BTreeMap::new();
        for doc in &request.documents {
            if let Ok(raw) = path(&doc.uri) {
                let p = filepath::clean(&raw);
                if p.ends_with(".php") && owned(root_path, Path::new(&p)) {
                    if p == new {
                        return Ok(None);
                    }
                    paths.insert(p.clone());
                    open.insert(p, doc.clone());
                }
            }
        }
        let mut result = WorkspaceEdit::default();
        for p in paths {
            ctx.check()?;
            if !owned(root_path, Path::new(&p)) {
                continue;
            }
            let doc = if let Some(doc) = open.remove(&p) {
                doc
            } else {
                let Ok(source) = std::fs::read_to_string(&p) else {
                    return Ok(None);
                };
                Arc::new(TextDocument::new(file_uri(&p), &source, 0))
            };
            let Some(root_node) = doc.root() else {
                return Ok(None);
            };
            let document =
                self.0
                    .bind_document(&p, i64::from(doc.version), &root_node, doc.source());
            let Some(edits) = edits::plan(
                ctx,
                &change,
                &doc,
                &snapshot,
                &document,
                &root_node,
                p == old,
            )?
            else {
                return Ok(None);
            };
            if !edits.is_empty() {
                let uri = if p == old {
                    file.old_uri.clone()
                } else {
                    doc.uri.clone()
                };
                let edits = edits
                    .into_iter()
                    .map(|edit| {
                        TextEdit::new(
                            swlsp_rewrite::protocol_range(doc.line_index(), edit.range),
                            edit.new_text,
                        )
                    })
                    .collect();
                result.changes.insert(uri, edits);
            }
        }
        if self.0.revision() != revision || !result.changes.contains_key(&file.old_uri) {
            return Ok(None);
        }
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests;
