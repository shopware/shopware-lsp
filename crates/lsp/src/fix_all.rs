//! "Fix all in file" (`quickfix`) and `source.fixAll`: apply quick fixes
//! sequentially to an in-memory copy of a document, re-running inspections
//! between steps rather than merging independently built edits. Fixes can
//! share side effects (two occurrences of a renamed type both adding its
//! import, or each seeing the other keep an old import in use), which only
//! sequential application gets right. The result is one validated edit of
//! the original document.

use std::collections::HashSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use swlsp_lsp_protocol as protocol;
use swlsp_rewrite::{DocumentPlan, Edit, ElementHandle, WorkspacePlan};
use swlsp_syntax::{TextRange, TextSize};

use crate::context::{BoxError, Context};
use crate::diagnostics::protocol_range;
use crate::document::{TextDocument, diagnostic_element, parse_path};
use crate::inspection::{
    DiagnosticEnvelope, DiagnosticId, DocumentResolver, DocumentSnapshot, FixContext, FixId,
    Problem, ProblemReporter, QuickFix, RegisteredInspection, code_string,
    decode_diagnostic_envelope, supports_language,
};
use crate::server::Server;

pub(crate) const FIX_ALL_SCHEMA: i64 = 3;
pub(crate) const SOURCE_FIX_ALL_SCHEMA: i64 = 4;
pub(crate) const SOURCE_FIX_ALL_TITLE: &str = "Fix all auto-fixable problems";
const MAX_SOURCE_FIX_ALL_STEPS: usize = 500;

/// The data of a per-code fix-all code action, resolved lazily.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct FixAllEnvelope {
    pub schema: i64,
    pub inspection: String,
    pub code: DiagnosticId,
    pub fix: FixId,
    pub uri: String,
    pub version: i32,
}

/// The data of a `source.fixAll` code action, resolved lazily.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SourceFixAllEnvelope {
    pub schema: i64,
    pub uri: String,
    pub version: i32,
}

/// Resolves the in-memory `current` snapshot for its own URI and delegates
/// other URIs to the server's document resolver.
struct OverlayDocumentResolver {
    inner: Arc<dyn DocumentResolver>,
    current: Arc<TextDocument>,
}

impl DocumentResolver for OverlayDocumentResolver {
    fn resolve_document(&self, ctx: &Context, uri: &str) -> Result<DocumentSnapshot, BoxError> {
        if uri == self.current.uri {
            return Ok(DocumentSnapshot {
                version: Some(self.current.version),
                document: self.current.clone(),
            });
        }
        self.inner.resolve_document(ctx, uri)
    }

    fn open_document(&self, uri: &str) -> Option<Arc<TextDocument>> {
        if uri == self.current.uri {
            return Some(self.current.clone());
        }
        self.inner.open_document(uri)
    }
}

#[derive(Default)]
struct Collector(Vec<Problem>);

impl ProblemReporter for Collector {
    fn report(&mut self, problem: Problem) -> Result<(), BoxError> {
        self.0.push(problem);
        Ok(())
    }
}

impl Server {
    /// How many published diagnostics of `document` have `code` and offer
    /// `fix`.
    pub(crate) fn fix_all_candidates(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
        code: &DiagnosticId,
        fix: &FixId,
    ) -> usize {
        self.diagnostics_for_document(ctx, document)
            .iter()
            .filter(|diagnostic| {
                code_string(diagnostic.code.as_ref()).as_deref() == Some(code.0.as_str())
            })
            .filter_map(|diagnostic| decode_diagnostic_envelope(diagnostic.data.as_ref()).ok())
            .filter(|envelope| envelope.fixes.iter().any(|bound| &bound.id == fix))
            .count()
    }

    /// Applies `fix` to every problem with `code` in `document`, one at a
    /// time. `None` when no problem could be fixed.
    pub(crate) fn fix_all_plan(
        &self,
        ctx: &Context,
        registered: &RegisteredInspection,
        document: &Arc<TextDocument>,
        code: &DiagnosticId,
        fix_id: &FixId,
    ) -> Result<Option<WorkspacePlan>, BoxError> {
        let Some(fix) = registered.fixes.get(fix_id) else {
            return Ok(None);
        };
        let Some(rewrite) = fix
            .as_rewrite()
            .filter(|rewrite| rewrite.supports_fix_all())
        else {
            return Ok(None);
        };
        let Some(language) = document.language else {
            return Ok(None);
        };
        let suppressions = self.registry().suppressions.get(&language).cloned();
        let mut current = document.clone();
        let mut remaining = usize::MAX;
        let mut applied = 0;
        loop {
            ctx.check()?;
            let suppressed = suppressions.as_ref().map(|read| read(&current));
            let mut collector = Collector::default();
            registered
                .inspection
                .inspect(ctx, &current, &mut collector)?;
            let candidates: Vec<Problem> = collector
                .0
                .into_iter()
                .filter(|problem| &problem.id == code)
                .filter(|problem| problem.fixes.iter().any(|bound| &bound.id == fix_id))
                .filter(|problem| {
                    !suppressed
                        .as_ref()
                        .is_some_and(|set| set.suppresses(problem.range.start(), &problem.id))
                })
                .collect();
            // Every step must fix a problem; a fix that leaves its problem
            // in place ends the run instead of looping.
            if candidates.is_empty() || candidates.len() >= remaining {
                break;
            }
            remaining = candidates.len();
            let Some(next) = self.apply_one(ctx, rewrite, &current, &candidates[0], fix_id)? else {
                break;
            };
            current = next;
            applied += 1;
        }
        if applied == 0 || current.source() == document.source() {
            return Ok(None);
        }
        let edit = difference(document.source(), current.source());
        Ok(Some(WorkspacePlan {
            documents: vec![
                DocumentPlan::new(
                    document.uri.clone(),
                    Some(document.version),
                    document.source_arc().clone(),
                    vec![edit],
                )
                .with_line_index(document.line_index_arc().clone()),
            ],
            ..WorkspacePlan::default()
        }))
    }

    /// `document` after fixing `problem`, as a new in-memory version; `None`
    /// when the fix edits other documents or cannot be built.
    fn apply_one(
        &self,
        ctx: &Context,
        rewrite: &dyn crate::inspection::RewriteQuickFix,
        document: &Arc<TextDocument>,
        problem: &Problem,
        fix_id: &FixId,
    ) -> Result<Option<Arc<TextDocument>>, BoxError> {
        let (Some(language), Some(root)) = (document.language, document.root()) else {
            return Ok(None);
        };
        let Some(bound) = problem.fixes.iter().find(|bound| &bound.id == fix_id) else {
            return Ok(None);
        };
        let Some(element) = problem
            .element
            .clone()
            .or_else(|| diagnostic_element(&root, problem.range))
        else {
            return Ok(None);
        };
        let context = FixContext {
            document: document.clone(),
            diagnostic: protocol::Diagnostic {
                range: protocol_range(document.line_index(), problem.range),
                code: Some(Value::String(problem.id.0.clone())),
                message: problem.message.clone(),
                ..protocol::Diagnostic::default()
            },
            anchor: ElementHandle::new(document.uri.clone(), document.version, language, element),
            problem_payload: problem.payload.clone(),
            fix_payload: bound.payload.clone(),
            documents: self.document_resolver(),
        };
        let Ok(plan) = rewrite.build(ctx, &context) else {
            return Ok(None);
        };
        let [only] = plan.documents.as_slice() else {
            return Ok(None);
        };
        if only.uri != document.uri || !plan.creates.is_empty() || !plan.deletes.is_empty() {
            return Ok(None);
        }
        let updated = only.apply()?;
        Ok(Some(Arc::new(TextDocument::new(
            document.uri.clone(),
            &updated,
            document.version + 1,
        ))))
    }

    /// Whether `document` has at least one diagnostic with an unambiguous
    /// preferred single-document rewrite quick fix eligible for `source.fixAll`.
    pub(crate) fn has_source_fix_all_candidate(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> bool {
        if !self.diagnostic_policy(&document.uri).enabled {
            return false;
        }
        let diagnostics = self.diagnostics_for_document(ctx, document);
        diagnostics.iter().any(|diagnostic| {
            !ctx.is_cancelled()
                && self
                    .eligible_source_fix(ctx, document, diagnostic)
                    .is_some()
        })
    }

    /// Applies every unambiguous preferred single-document rewrite quick fix
    /// across all active inspections in `document`, one at a time in memory.
    /// Returns `Ok(None)` when no fix changes the document.
    pub(crate) fn source_fix_all_plan(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Option<WorkspacePlan>, BoxError> {
        if !self.diagnostic_policy(&document.uri).enabled
            || document.language.is_none()
            || document.tree().is_none()
        {
            return Ok(None);
        }
        let mut current = document.clone();
        let mut seen = HashSet::new();
        let mut applied = 0usize;
        while applied < MAX_SOURCE_FIX_ALL_STEPS {
            ctx.check()?;
            seen.insert(current.source().to_owned());
            let diagnostics = if Arc::ptr_eq(&current, document) {
                self.diagnostics_for_document(ctx, document)
            } else {
                self.collect_diagnostics_uncached(ctx, &current)
            };
            let mut stepped = false;
            for diagnostic in &diagnostics {
                ctx.check()?;
                let Some((fix, fix_context)) = self.eligible_source_fix(ctx, &current, diagnostic)
                else {
                    continue;
                };
                let Some(rewrite) = fix.as_rewrite() else {
                    continue;
                };
                let Ok(plan) = rewrite.build(ctx, &fix_context) else {
                    continue;
                };
                let [only] = plan.documents.as_slice() else {
                    continue;
                };
                if only.uri != current.uri || !plan.creates.is_empty() || !plan.deletes.is_empty() {
                    continue;
                }
                let Ok(updated) = only.apply() else {
                    continue;
                };
                if updated == current.source() || seen.contains(&updated) {
                    continue;
                }
                if let Some((_, parse)) = parse_path(&current.uri, &updated)
                    && parse.errors.len() > current.parse_errors().len()
                {
                    continue;
                }
                current = Arc::new(TextDocument::new(
                    document.uri.clone(),
                    &updated,
                    current.version + 1,
                ));
                applied += 1;
                stepped = true;
                break;
            }
            if !stepped {
                break;
            }
        }
        if applied == 0 || current.source() == document.source() {
            return Ok(None);
        }
        let edit = difference(document.source(), current.source());
        Ok(Some(WorkspacePlan {
            documents: vec![
                DocumentPlan::new(
                    document.uri.clone(),
                    Some(document.version),
                    document.source_arc().clone(),
                    vec![edit],
                )
                .with_line_index(document.line_index_arc().clone()),
            ],
            ..WorkspacePlan::default()
        }))
    }

    /// Returns the sole unambiguous preferred single-document rewrite fix for
    /// `diagnostic` on `document`, if any.
    fn eligible_source_fix(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
        diagnostic: &protocol::Diagnostic,
    ) -> Option<(Arc<dyn QuickFix>, FixContext)> {
        let (language, tree) = (document.language?, document.tree()?);
        let envelope: DiagnosticEnvelope =
            decode_diagnostic_envelope(diagnostic.data.as_ref()).ok()?;
        if envelope.uri != document.uri
            || envelope.document_version != document.version
            || code_string(diagnostic.code.as_ref()).as_deref() != Some(envelope.code.0.as_str())
        {
            return None;
        }
        let registry = self.registry();
        let registered = registry.inspections.inspection(&envelope.inspection)?;
        let owner = registry.inspections.by_code.get(&envelope.code)?;
        if !Arc::ptr_eq(owner, registered)
            || !supports_language(&registered.definition, document.language)
            || !self.inspection_action_enabled(&document.uri, registered, &envelope.code)
        {
            return None;
        }
        if envelope
            .anchor
            .resolve(&document.uri, document.version, language, tree)
            .is_err()
        {
            return None;
        }
        let documents: Arc<dyn DocumentResolver> = Arc::new(OverlayDocumentResolver {
            inner: self.document_resolver(),
            current: document.clone(),
        });
        let mut eligible: Option<(Arc<dyn QuickFix>, FixContext)> = None;
        for bound in &envelope.fixes {
            let Some(fix) = registered.fixes.get(&bound.id) else {
                continue;
            };
            if !fix
                .as_rewrite()
                .is_some_and(|rewrite| rewrite.supports_fix_all())
            {
                continue;
            }
            let fix_context = FixContext {
                document: document.clone(),
                diagnostic: diagnostic.clone(),
                anchor: envelope.anchor.clone(),
                problem_payload: envelope.payload.clone(),
                fix_payload: bound.payload.clone(),
                documents: documents.clone(),
            };
            let Ok(Some(presentation)) = fix.present(ctx, &fix_context) else {
                continue;
            };
            if !presentation.preferred
                || presentation.kind.as_ref() != Some(&protocol::CodeActionKind::QUICKFIX)
            {
                continue;
            }
            if eligible.is_some() {
                // Multiple preferred quick fixes need a user decision.
                return None;
            }
            eligible = Some((fix.clone(), fix_context));
        }
        eligible
    }
}

/// One edit turning `source` into `result`: the differing middle.
fn difference(source: &str, result: &str) -> Edit {
    let mut prefix = source
        .bytes()
        .zip(result.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !source.is_char_boundary(prefix) || !result.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let max_suffix = (source.len() - prefix).min(result.len() - prefix);
    let mut suffix = source
        .bytes()
        .rev()
        .zip(result.bytes().rev())
        .take(max_suffix)
        .take_while(|(a, b)| a == b)
        .count();
    while !source.is_char_boundary(source.len() - suffix)
        || !result.is_char_boundary(result.len() - suffix)
    {
        suffix -= 1;
    }
    Edit::new(
        TextRange::new(
            TextSize::from(prefix as u32),
            TextSize::from((source.len() - suffix) as u32),
        ),
        &result[prefix..result.len() - suffix],
    )
}
