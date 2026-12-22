//! Explicit PHPUnit coverage takes precedence over a matching filename.
use super::{PHPUnit, TEST_CASE, owned};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;
use swlsp_ide::codelens::{
    related_lens, related_protocol_range, related_source_line, related_target,
    unique_related_targets,
};
use swlsp_language::LanguageId;
use swlsp_lsp::{Context, TextDocument};
use swlsp_php::covered_classes;
use swlsp_php_semantic::{Snapshot, SymbolKind};
use swlsp_textutil::FoldAsciiMatcher;
use swlsp_uriutil::{filepath, path};

fn may_cover(doc: &TextDocument) -> bool {
    static MATCHER: LazyLock<FoldAsciiMatcher> =
        LazyLock::new(|| FoldAsciiMatcher::new(&["CoversClass"]));
    struct HasCoverage(bool);
    doc.memoized_analysis(0, 0, || HasCoverage(MATCHER.contains_str(doc.source())))
        .0
}

pub(super) fn location(file: &str, offset: u32, open: Option<&TextDocument>) -> Option<String> {
    let line = if let Some(doc) = open {
        i64::from(doc.line_index().position_utf16(offset).0) + 1
    } else {
        if !Path::new(file).is_file() {
            return None;
        }
        related_source_line(file, offset)
    };
    Some(related_target(file, line))
}

impl PHPUnit {
    pub(super) fn covering_tests(
        &self,
        ctx: &Context,
        root: &Path,
        snapshot: &Snapshot,
        name: &str,
    ) -> Option<Vec<String>> {
        let mut paths: BTreeSet<_> = self
            .php
            .coverage_paths(name)
            .ok()?
            .into_iter()
            .map(|p| filepath::clean(&p))
            .collect();
        // An open test may have gained an attribute since the last index.
        // Always shadow the disk entry, even if the attribute was removed.
        let mut result = Vec::new();
        for doc in self.server.open_documents() {
            if ctx.is_cancelled() {
                return None;
            }
            if doc.language != Some(LanguageId::Php) {
                continue;
            }
            let Ok(raw) = path(&doc.uri) else { continue };
            let file = filepath::clean(&raw);
            paths.remove(&file);
            if !owned(root, Path::new(&file)) || !may_cover(&doc) {
                continue;
            }
            let Some(state) = self.bound_state(&doc, &file) else {
                continue;
            };
            collect(&state.snapshot, name, &file, Some(&doc), &mut result);
        }
        for file in paths {
            if ctx.is_cancelled() {
                return None;
            }
            if owned(root, Path::new(&file)) {
                collect(snapshot, name, &file, None, &mut result);
            }
        }
        Some(result)
    }

    fn covered_location(
        &self,
        ctx: &Context,
        root: &Path,
        snapshot: &Snapshot,
        name: &str,
    ) -> Option<String> {
        match snapshot.class_views(name).as_slice() {
            [target] => {
                let target_path = filepath::clean(target.path());
                if owned(root, Path::new(&target_path)) {
                    return self.locate(snapshot, name, &target_path, false);
                }
            }
            [] => {}
            _ => return None,
        }
        // A newly created source file may exist only in the editor. Check
        // matching stems, then require a unique semantic declaration.
        let short = name.rsplit('\\').next()?;
        let mut found = None;
        for doc in self.server.open_documents() {
            if ctx.is_cancelled() {
                return None;
            }
            if doc.language != Some(LanguageId::Php) {
                continue;
            }
            let Ok(raw) = path(&doc.uri) else {
                continue;
            };
            let file = filepath::clean(&raw);
            let file_path = Path::new(&file);
            if owned(root, file_path)
                && file_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case(short))
                && let Some(location) = self.locate(snapshot, name, &file, false)
                && found.replace(location).is_some()
            {
                return None;
            }
        }
        found
    }

    // A test class need not match the file stem, and several can share a file.
    pub(super) fn explicit_lenses(
        &self,
        ctx: &Context,
        doc: &TextDocument,
    ) -> Vec<swlsp_lsp_protocol::CodeLens> {
        if doc.language != Some(LanguageId::Php) || !may_cover(doc) {
            return vec![];
        }
        let (Some(model), Ok(raw)) = (self.php.project(), path(&doc.uri)) else {
            return vec![];
        };
        let file = filepath::clean(&raw);
        let root_clean = filepath::clean(&model.root.to_string_lossy());
        let root_path = Path::new(&root_clean);
        if !owned(root_path, Path::new(&file)) {
            return vec![];
        }
        let Some(state) = self.bound_state(doc, &file) else {
            return vec![];
        };
        let mut result = Vec::new();
        for class in &state.document.symbols {
            if ctx.is_cancelled() {
                break;
            }
            if class.kind != SymbolKind::Class
                || class.attributes().is_empty()
                || !state
                    .snapshot
                    .is_subtype_of(&class.fully_qualified, TEST_CASE)
            {
                continue;
            }
            let mut targets = Vec::new();
            for name in covered_classes(class.attributes()) {
                if ctx.is_cancelled() {
                    return vec![];
                }
                if let Some(location) =
                    self.covered_location(ctx, root_path, &state.snapshot, &name)
                {
                    targets.push(location);
                }
            }
            let targets = unique_related_targets(targets);
            let title = match targets.len() {
                0 => continue,
                1 => "Go to tested class".to_owned(),
                n => format!("Go to {n} covered classes"),
            };
            result.push(related_lens(
                related_protocol_range(class.selection_range, doc.line_index()),
                title,
                targets,
            ));
        }
        result
    }
}

fn collect(
    snapshot: &Snapshot,
    name: &str,
    file: &str,
    open: Option<&TextDocument>,
    result: &mut Vec<String>,
) {
    for symbol in snapshot.class_declarations_in(file) {
        if covered_classes(&symbol.attributes()).any(|covered| covered.eq_ignore_ascii_case(name))
            && snapshot.is_subtype_of(symbol.fully_qualified(), TEST_CASE)
            && let Some(target) = location(file, symbol.selection_range().start().into(), open)
        {
            result.push(target);
        }
    }
}
