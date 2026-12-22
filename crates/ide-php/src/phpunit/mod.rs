//! PHPUnit class navigation and test scaffolding share the same package layout.
mod coverage;
mod layout;

use layout::Target;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use swlsp_ide::codelens::{related_lens, related_protocol_range, unique_related_targets};
use swlsp_language::LanguageId;
use swlsp_lsp::{
    ActionProvider, CodeActionRequest, CodeLensProvider, CodeLensRequest, Context,
    DocumentResolver, ProviderResult, TextDocument, WeakServer,
};
use swlsp_lsp_protocol::{CodeAction, CodeActionKind, CodeLens, Range};
use swlsp_php::{PhpIndex, covered_classes};
use swlsp_php_project::{Model, Psr4Mapping};
use swlsp_php_semantic::{Document, Flags, Snapshot, SymbolKind};
use swlsp_rewrite::CreateFilePlan;
use swlsp_uriutil::{file_uri, filepath, path};

const TEST_CASE: &str = "PHPUnit\\Framework\\TestCase";
const MAPPING_CACHE_LIMIT: usize = 256;

pub(super) struct PHPUnit {
    php: PhpIndex,
    server: WeakServer,
    mappings: Mutex<HashMap<PathBuf, CachedMappings>>,
}

type ManifestStamp = (PathBuf, Option<SystemTime>, u64);

struct CachedMappings {
    model_ptr: usize,
    manifest: Option<ManifestStamp>,
    mappings: Arc<Vec<Psr4Mapping>>,
}

pub(super) struct BoundState {
    pub document: Document,
    pub snapshot: Arc<Snapshot>,
}

struct Links {
    range: Range,
    test: bool,
    targets: Vec<String>,
    missing: Option<(Target, String)>,
}

fn owned(root: &Path, file: &Path) -> bool {
    file.strip_prefix(root).is_ok_and(|p| {
        p.components()
            .all(|c| matches!(c, std::path::Component::Normal(name) if name != "vendor"))
    })
}

fn nested_manifest(root: &Path, dir: &Path) -> Option<ManifestStamp> {
    let mut current = dir.to_path_buf();
    loop {
        if current == root {
            return None;
        }
        let manifest = current.join("composer.json");
        if let Ok(meta) = std::fs::metadata(&manifest)
            && meta.is_file()
        {
            return Some((manifest, meta.modified().ok(), meta.len()));
        }
        if !current.pop() || !current.starts_with(root) {
            return None;
        }
    }
}

impl PHPUnit {
    pub(super) fn new(php: PhpIndex, server: WeakServer) -> Self {
        Self {
            php,
            server,
            mappings: Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn bound_state(
        &self,
        doc: &TextDocument,
        clean_path: &str,
    ) -> Option<Arc<BoundState>> {
        let root = doc.root()?;
        let revision = self.php.revision();
        Some(doc.memoized_analysis(self.php.identity(), revision, || {
            let document =
                self.php
                    .bind_document(clean_path, i64::from(doc.version), &root, doc.source());
            let snapshot = self.php.semantic_snapshot().with_declarations(&document);
            BoundState { document, snapshot }
        }))
    }

    fn mappings_for(
        &self,
        model: &Arc<Model>,
        root: &Path,
        dir: &Path,
    ) -> Option<(Arc<Vec<Psr4Mapping>>, bool)> {
        let manifest = nested_manifest(root, dir);
        let is_nested = manifest.is_some();
        let model_ptr = Arc::as_ptr(model) as usize;
        if let Ok(cache) = self.mappings.lock()
            && let Some(entry) = cache.get(dir)
            && entry.model_ptr == model_ptr
            && entry.manifest == manifest
        {
            return Some((Arc::clone(&entry.mappings), is_nested));
        }
        let mappings = Arc::new(model.psr4_mappings_for_directory(dir).ok()?);
        if let Ok(mut cache) = self.mappings.lock() {
            if cache.len() >= MAPPING_CACHE_LIMIT {
                cache.clear();
            }
            cache.insert(
                dir.to_path_buf(),
                CachedMappings {
                    model_ptr,
                    manifest,
                    mappings: Arc::clone(&mappings),
                },
            );
        }
        Some((mappings, is_nested))
    }

    fn links(&self, ctx: &Context, doc: &TextDocument, selection: Option<Range>) -> Option<Links> {
        if doc.language != Some(LanguageId::Php) || ctx.is_cancelled() {
            return None;
        }
        let model = self.php.project()?;
        let source = filepath::clean(&path(&doc.uri).ok()?);
        let root_clean = filepath::clean(&model.root.to_string_lossy());
        let root_path = Path::new(&root_clean);
        let file = Path::new(&source);
        if !owned(root_path, file) {
            return None;
        }
        let stem = file.file_stem()?.to_str()?;
        let state = self.bound_state(doc, &source)?;
        let class = state.document.symbols.iter().find(|s| {
            matches!(s.kind, SymbolKind::Class | SymbolKind::Enum)
                && !s.flags.has(Flags::SYNTHETIC)
                && s.name.as_str() == stem
        })?;
        let range = related_protocol_range(class.selection_range, doc.line_index());
        if selection.is_some_and(|r| r.end < range.start || r.start > range.end) {
            return None;
        }
        let name = class.fully_qualified.as_str();
        let test = state.snapshot.is_subtype_of(name, TEST_CASE);
        if test
            && (selection.is_some()
                || !stem.ends_with("Test")
                || covered_classes(class.attributes()).next().is_some())
        {
            return None;
        }
        let (mappings, is_nested) = self.mappings_for(&model, root_path, file.parent()?)?;
        let mut candidates = layout::targets(&mappings, file, name, test);
        // Shopware's split packages have their own src/Core/composer.json
        // while the workspace manifest owns the test suites. Require the
        // workspace mapping to reproduce both the class name and its path.
        if candidates.is_empty() && is_nested {
            let (root_mappings, _) = self.mappings_for(&model, root_path, root_path)?;
            candidates = layout::targets(&root_mappings, file, name, test);
        }
        let mut targets = if test {
            Vec::new()
        } else {
            self.covering_tests(ctx, root_path, &state.snapshot, name)?
        };
        let mut missing = Vec::new();
        for candidate in candidates {
            if ctx.is_cancelled() {
                return None;
            }
            let candidate_clean = filepath::clean(&candidate.path.to_string_lossy());
            if !owned(root_path, Path::new(&candidate_clean)) {
                continue;
            }
            if let Some(target) =
                self.locate(&state.snapshot, &candidate.name, &candidate_clean, !test)
            {
                targets.push(target);
            } else if selection.is_some() {
                missing.push(candidate);
            }
        }
        let targets = unique_related_targets(targets);
        let missing = if targets.is_empty() && selection.is_some() {
            let target = layout::destination(missing)?;
            // A mapped tests directory may itself be a symlink.
            let parent = target
                .path
                .parent()?
                .ancestors()
                .find(|p| p.symlink_metadata().is_ok())?;
            if !parent.is_dir()
                || !parent
                    .canonicalize()
                    .ok()?
                    .starts_with(root_path.canonicalize().ok()?)
            {
                return None;
            }
            let target_clean = filepath::clean(&target.path.to_string_lossy());
            let uri = file_uri(&target_clean);
            if !state.snapshot.class_views(&target.name).is_empty()
                || self.server.open_document(&uri).is_some()
                || !target
                    .path
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                return None;
            }
            Some((target, name.to_owned()))
        } else {
            None
        };
        Some(Links {
            range,
            test,
            targets,
            missing,
        })
    }

    fn locate(&self, snapshot: &Snapshot, name: &str, path: &str, test: bool) -> Option<String> {
        let clean = filepath::clean(path);
        let open = self.server.open_document(&file_uri(&clean));
        let live = open.as_ref().and_then(|doc| self.bound_state(doc, &clean));
        let snapshot = live
            .as_ref()
            .map_or(snapshot, |state| state.snapshot.as_ref());
        let classes = snapshot.class_views(name);
        let [class] = classes.as_slice() else {
            return None;
        };
        if filepath::clean_cow(class.path()) != clean
            || !matches!(class.kind(), SymbolKind::Class | SymbolKind::Enum)
            || snapshot.is_subtype_of(name, TEST_CASE) != test
        {
            return None;
        }
        if test && covered_classes(&class.attributes()).next().is_some() {
            // The reverse coverage lookup already selected the matching tests.
            return None;
        }
        let offset = class.selection_range().start().into();
        coverage::location(&clean, offset, open.as_deref())
    }
}

impl CodeLensProvider for PHPUnit {
    fn get_code_lenses(
        &self,
        ctx: &Context,
        request: &CodeLensRequest,
    ) -> ProviderResult<Vec<CodeLens>> {
        let mut lenses = self.explicit_lenses(ctx, &request.document);
        let Some(links) = self.links(ctx, &request.document, None) else {
            return Ok(lenses);
        };
        let title = match links.targets.len() {
            0 => return Ok(lenses),
            1 if links.test => "Go to tested class".to_owned(),
            1 => "Go to PHPUnit test".to_owned(),
            _ if links.test => return Ok(lenses),
            n => format!("Go to {n} PHPUnit tests"),
        };
        lenses.push(related_lens(links.range, title, links.targets));
        swlsp_ide::codelens::sort_related_code_lenses(&mut lenses);
        Ok(lenses)
    }
    fn resolve_code_lens(
        &self,
        _ctx: &Context,
        _lens: &CodeLens,
    ) -> ProviderResult<Option<CodeLens>> {
        Ok(None)
    }
}

impl ActionProvider for PHPUnit {
    fn code_action_kinds(&self) -> Vec<CodeActionKind> {
        vec![CodeActionKind::REFACTOR_REWRITE]
    }
    fn get_code_actions(&self, _ctx: &Context, _request: &CodeActionRequest) -> Vec<CodeAction> {
        vec![]
    }

    fn create_file_action(
        &self,
        ctx: &Context,
        request: &CodeActionRequest,
    ) -> Option<(String, CodeActionKind, CreateFilePlan)> {
        let doc = request.document.as_ref()?;
        if !doc.parse_errors().is_empty() {
            return None;
        }
        let (target, subject) = self.links(ctx, doc, Some(request.params.range))?.missing?;
        if !crate::psr4::valid_name(&target.name) {
            return None;
        }
        let (namespace, class) = target.name.rsplit_once('\\')?;
        let coverage = if self
            .php
            .project()?
            .dependency_version(&["phpunit/phpunit"])
            .is_some_and(|v| v.major >= 10)
        {
            format!("#[\\PHPUnit\\Framework\\Attributes\\CoversClass(\\{subject}::class)]\n")
        } else {
            String::new()
        };
        let content = format!(
            "<?php declare(strict_types=1);\n\nnamespace {namespace};\n\nuse PHPUnit\\Framework\\TestCase;\n\n{coverage}final class {class} extends TestCase\n{{\n    public function testExample(): void\n    {{\n        self::markTestIncomplete();\n    }}\n}}\n"
        );
        let target_clean = filepath::clean(&target.path.to_string_lossy());
        Some((
            format!("Create PHPUnit test '{class}'"),
            CodeActionKind::REFACTOR_REWRITE,
            CreateFilePlan {
                uri: file_uri(&target_clean),
                content,
            },
        ))
    }
}
