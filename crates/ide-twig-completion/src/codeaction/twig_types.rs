//! Generate a template's native types tag from the current caller snapshots.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use swlsp_ide::codeaction::is_administration_twig_path;
use swlsp_language::LanguageId;
use swlsp_lsp::{ActionProvider, CodeActionRequest, Context, TextDocument, WeakServer};
use swlsp_lsp_protocol::{CodeAction, CodeActionKind};
use swlsp_php::{PhpIndex, TwigTemplateContext, extract_twig_template_contexts};
use swlsp_rewrite::{Builder, DocumentPlan, WorkspacePlan};
use swlsp_twig::{PhpAccessResolver, TwigIndexer, same_path, types_tag_insertion};
use swlsp_uriutil::{filepath, path};

pub struct TwigTypesProvider {
    twig: Arc<TwigIndexer>,
    php: Option<PhpIndex>,
    server: WeakServer,
}

impl TwigTypesProvider {
    pub fn new(twig: Arc<TwigIndexer>, php: Option<PhpIndex>, server: WeakServer) -> Self {
        Self { twig, php, server }
    }

    fn action(&self, ctx: &Context, request: &CodeActionRequest) -> Option<CodeAction> {
        let doc = request.document.as_ref()?;
        if ctx.is_cancelled() || doc.language != Some(LanguageId::Twig) {
            return None;
        }
        let file = path(&doc.uri).ok()?;
        if is_administration_twig_path(&file) {
            return None;
        }
        let root = request.root.as_ref()?;
        let (offset, text) = self.cached_insertion(ctx, doc, &file, root)?;
        let mut builder = Builder::new(doc.source());
        builder.insert(offset, text).ok()?;
        let plan = WorkspacePlan {
            documents: vec![
                DocumentPlan::new(
                    &doc.uri,
                    Some(doc.version),
                    doc.source_arc().clone(),
                    builder.finish().ok()?,
                )
                .with_line_index(doc.line_index_arc().clone()),
            ],
            ..Default::default()
        };
        Some(CodeAction {
            title: "Generate Twig types from callers".to_owned(),
            kind: Some(CodeActionKind::REFACTOR_REWRITE),
            edit: Some(swlsp_lsp::compile_workspace_edit(&plan).ok()?),
            ..Default::default()
        })
    }

    /// Cache per document snapshot and caller revision so repeated cursor
    /// moves do not re-query SQLite or re-parse caller templates from disk.
    fn cached_insertion(
        &self,
        ctx: &Context,
        doc: &TextDocument,
        file: &str,
        root: &swlsp_syntax::SyntaxNode,
    ) -> Option<(u32, String)> {
        let revision = self.inputs_revision();
        let cell = doc.memoized_analysis(self as *const _ as usize, revision, || {
            Mutex::<Option<Option<(u32, String)>>>::new(None)
        });
        if let Some(cached) = cell.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            return cached;
        }
        let renders = self.php_renders(ctx, file)?;
        let resolver =
            PhpAccessResolver::new(self.php.as_ref(), Some(&self.twig)).for_document(root);
        let inputs = resolver.infer_template_inputs(file, root, &renders, || ctx.is_cancelled());
        if ctx.is_cancelled() {
            return None;
        }
        let insertion = types_tag_insertion(root, doc.source(), &inputs);
        *cell.lock().unwrap_or_else(|e| e.into_inner()) = Some(insertion.clone());
        insertion
    }

    fn inputs_revision(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.twig.revision().hash(&mut hasher);
        if let Some(php) = &self.php {
            php.analysis_revision().hash(&mut hasher);
            let mut open_php: Vec<(String, i32)> = self
                .server
                .open_documents()
                .into_iter()
                .filter(|doc| doc.language == Some(LanguageId::Php))
                .map(|doc| (doc.uri.clone(), doc.version))
                .collect();
            open_php.sort();
            open_php.hash(&mut hasher);
        }
        hasher.finish()
    }

    fn php_renders(&self, ctx: &Context, file: &str) -> Option<Vec<TwigTemplateContext>> {
        let Some(php) = &self.php else {
            return Some(Vec::new());
        };
        let names = self.twig.template_names(file);
        let mut saved = php.twig_render_contexts(&names).ok()?;
        let filename = filepath::base(file);
        let mut result = Vec::new();
        for doc in self.server.open_documents() {
            if ctx.is_cancelled() {
                return None;
            }
            if doc.language != Some(LanguageId::Php) {
                continue;
            }
            let Ok(path) = path(&doc.uri) else { continue };
            // A deleted render call must also mask its saved counterpart.
            saved.retain(|(caller, _)| !same_path(caller, &path));
            if !doc.source().contains(&filename) && !doc.source().contains("Template") {
                continue;
            }
            let Some(state) = swlsp_lsp_phpanalysis::for_document(php, &doc)
                .ok()
                .flatten()
            else {
                continue;
            };
            let Some(root) = doc.root() else {
                continue;
            };
            let contexts =
                doc.memoized_analysis(self as *const _ as usize, php.analysis_revision(), || {
                    extract_twig_template_contexts(&path, &root, doc.source(), &state.document)
                });
            result.extend(
                contexts
                    .iter()
                    .filter(|c| names.contains(&c.template))
                    .cloned(),
            );
        }
        result.extend(saved.into_iter().map(|(_, context)| context));
        Some(result)
    }
}

impl ActionProvider for TwigTypesProvider {
    fn code_action_kinds(&self) -> Vec<CodeActionKind> {
        vec![CodeActionKind::REFACTOR_REWRITE]
    }

    fn get_code_actions(&self, ctx: &Context, request: &CodeActionRequest) -> Vec<CodeAction> {
        self.action(ctx, request).into_iter().collect()
    }
}

#[cfg(test)]
#[path = "tests/twig_types.rs"]
mod tests;
