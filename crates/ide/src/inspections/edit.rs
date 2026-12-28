//! Universal source-edit quick fixes: single or multi-range edits, optional
//! whole-line removal, and optional analyzer revalidation for fixes whose
//! validity depends on indexed files outside the edited document.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use swlsp_lsp::{
    BoundFix, BoxError, Context, FixContext, FixId, FixPresentation, FixResolution, Problem,
    QuickFix, RewriteQuickFix, bind_fix,
};
use swlsp_rewrite::{Builder, HandleError, WorkspacePlan};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

use crate::diagnostics::ProblemAnalyzer;
use crate::inspections::inspection::diagnostic_payload;
use crate::inspections::rewrite_node::whole_line;
use crate::inspections::suggestion::suggestion_fix;

/// Stable fix ID for validated single- or multi-range edits ([`EditFix`]).
pub const EDIT_FIX_ID: &str = "apply-source-edits";

/// Stable fix ID for lazy edits revalidated by re-running the inspection's
/// analyzer ([`RevalidatedEditFix`]).
pub const REVALIDATED_EDIT_FIX_ID: &str = "apply-revalidated-edits";

fn is_false(value: &bool) -> bool {
    !*value
}

/// One validated byte-range edit inside the diagnostic document.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SourceEdit {
    pub start: u32,
    pub end: u32,
    /// Exact text expected at `start..end` (required whenever `start < end`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub expected: String,
    /// Optional text expected immediately before `start` (useful for
    /// zero-width insertions outside the diagnostic anchor).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub expected_before: String,
    /// Replacement text; empty for deletion.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub replacement: String,
    /// With an empty replacement, removes the whole line when nothing else
    /// shares it.
    #[serde(skip_serializing_if = "is_false")]
    pub remove_line: bool,
}

impl SourceEdit {
    /// Replaces `range` (verifying it still holds `expected`) with `replacement`.
    pub fn replace(
        range: TextRange,
        expected: impl Into<String>,
        replacement: impl Into<String>,
    ) -> Self {
        Self {
            start: u32::from(range.start()),
            end: u32::from(range.end()),
            expected: expected.into(),
            expected_before: String::new(),
            replacement: replacement.into(),
            remove_line: false,
        }
    }

    /// Replaces `node`'s trimmed range with `replacement`.
    pub fn replace_node(node: &SyntaxNode, replacement: impl Into<String>) -> Self {
        Self::replace(
            node.range_trimmed_trivia(),
            node.text().to_string().trim(),
            replacement,
        )
    }

    /// Deletes `range` (verifying it still holds `expected`).
    pub fn delete(range: TextRange, expected: impl Into<String>) -> Self {
        Self::replace(range, expected, "")
    }

    /// Deletes `range` and its line when nothing else shares the line.
    pub fn delete_line(range: TextRange, expected: impl Into<String>) -> Self {
        Self {
            remove_line: true,
            ..Self::delete(range, expected)
        }
    }

    /// Deletes `node`'s trimmed range and its line when nothing else shares it.
    pub fn delete_node_line(node: &SyntaxNode) -> Self {
        Self::delete_line(node.range_trimmed_trivia(), node.text().to_string().trim())
    }

    /// Inserts `text` at byte `offset`.
    pub fn insert(offset: u32, text: impl Into<String>) -> Self {
        Self {
            start: offset,
            end: offset,
            expected: String::new(),
            expected_before: String::new(),
            replacement: text.into(),
            remove_line: false,
        }
    }

    /// Inserts `text` at byte `offset`, verifying `expected_before` ends at `offset`.
    pub fn insert_after(
        offset: u32,
        expected_before: impl Into<String>,
        text: impl Into<String>,
    ) -> Self {
        Self {
            start: offset,
            end: offset,
            expected: String::new(),
            expected_before: expected_before.into(),
            replacement: text.into(),
            remove_line: false,
        }
    }
}

/// Serializable payload carried by [`EditFix`] and [`RevalidatedEditFix`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SourceEditPayload {
    pub title: String,
    pub edits: Vec<SourceEdit>,
    /// Whether the rewrite preserves behavior (only preferred fixes are
    /// applied automatically by `check --fix`).
    #[serde(skip_serializing_if = "is_false")]
    pub preferred: bool,
    /// Compute the plan lazily on `codeAction/resolve`.
    #[serde(skip_serializing_if = "is_false")]
    pub lazy: bool,
}

/// Ergonomic builder for a [`BoundFix`] backed by [`EditFix`] or
/// [`RevalidatedEditFix`].
#[derive(Debug, Clone)]
pub struct EditPlan {
    payload: SourceEditPayload,
    revalidate: bool,
}

impl EditPlan {
    /// Starts a preferred, eager edit plan with `title`.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            payload: SourceEditPayload {
                title: title.into(),
                edits: Vec::new(),
                preferred: true,
                lazy: false,
            },
            revalidate: false,
        }
    }

    /// Builds an edit plan from already-compiled [`swlsp_rewrite::Edit`]s
    /// (for example from `JsEditor::finish`, `TwigEditor::finish`, or
    /// `Builder::finish`), recording each replaced range's original text from
    /// `source` so stale documents are rejected.
    pub fn from_edits(
        title: impl Into<String>,
        source: &str,
        edits: &[swlsp_rewrite::Edit],
    ) -> Self {
        let mut plan = Self::new(title);
        for edit in edits {
            let start = usize::from(edit.range.start());
            let end = usize::from(edit.range.end());
            if start < end {
                let expected = source.get(start..end).unwrap_or("");
                plan = plan.replace(edit.range, expected, edit.new_text.clone());
            } else {
                plan = plan.insert(u32::from(edit.range.start()), edit.new_text.clone());
            }
        }
        plan
    }

    pub fn edit(mut self, edit: SourceEdit) -> Self {
        self.payload.edits.push(edit);
        self
    }

    pub fn replace(
        self,
        range: TextRange,
        expected: impl Into<String>,
        replacement: impl Into<String>,
    ) -> Self {
        self.edit(SourceEdit::replace(range, expected, replacement))
    }

    pub fn replace_node(self, node: &SyntaxNode, replacement: impl Into<String>) -> Self {
        self.edit(SourceEdit::replace_node(node, replacement))
    }

    pub fn delete(self, range: TextRange, expected: impl Into<String>) -> Self {
        self.edit(SourceEdit::delete(range, expected))
    }

    pub fn delete_line(self, range: TextRange, expected: impl Into<String>) -> Self {
        self.edit(SourceEdit::delete_line(range, expected))
    }

    pub fn delete_node_line(self, node: &SyntaxNode) -> Self {
        self.edit(SourceEdit::delete_node_line(node))
    }

    pub fn insert(self, offset: u32, text: impl Into<String>) -> Self {
        self.edit(SourceEdit::insert(offset, text))
    }

    pub fn insert_after(
        self,
        offset: u32,
        expected_before: impl Into<String>,
        text: impl Into<String>,
    ) -> Self {
        self.edit(SourceEdit::insert_after(offset, expected_before, text))
    }

    pub fn preferred(mut self, preferred: bool) -> Self {
        self.payload.preferred = preferred;
        self
    }

    pub fn not_preferred(self) -> Self {
        self.preferred(false)
    }

    pub fn lazy(mut self) -> Self {
        self.payload.lazy = true;
        self
    }

    /// Re-runs the owning analyzer before applying the edits (implies lazy
    /// resolution and opts out of Fix All). Use when validity depends on
    /// indexed files outside the edited document.
    pub fn revalidate(mut self) -> Self {
        self.revalidate = true;
        self.payload.lazy = true;
        self
    }

    pub fn into_fix(self) -> BoundFix {
        let id = if self.revalidate {
            REVALIDATED_EDIT_FIX_ID
        } else {
            EDIT_FIX_ID
        };
        bind_fix(id, self.payload)
    }
}

/// Convenience methods for attaching built-in quick fixes directly on a
/// [`Problem`] inside an analyzer, without writing a custom [`QuickFix`] or
/// `bind` closure.
pub trait ProblemEditExt: Sized {
    fn with_edit_plan(self, plan: EditPlan) -> Self;

    fn with_replace_node(
        self,
        title: impl Into<String>,
        node: &SyntaxNode,
        replacement: impl Into<String>,
        preferred: bool,
    ) -> Self {
        self.with_edit_plan(
            EditPlan::new(title)
                .replace_node(node, replacement)
                .preferred(preferred),
        )
    }

    fn with_replace_range(
        self,
        title: impl Into<String>,
        range: TextRange,
        expected: impl Into<String>,
        replacement: impl Into<String>,
        preferred: bool,
    ) -> Self {
        self.with_edit_plan(
            EditPlan::new(title)
                .replace(range, expected, replacement)
                .preferred(preferred),
        )
    }

    fn with_delete_node_line(self, title: impl Into<String>, node: &SyntaxNode) -> Self {
        self.with_edit_plan(EditPlan::new(title).delete_node_line(node))
    }

    fn with_suggestion(self, replacement: impl Into<String>) -> Self;

    fn with_suggestions<I, S>(self, suggestions: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>;
}

impl ProblemEditExt for Problem {
    fn with_edit_plan(mut self, plan: EditPlan) -> Self {
        self.fixes.push(plan.into_fix());
        self
    }

    fn with_suggestion(mut self, replacement: impl Into<String>) -> Self {
        let replacement = replacement.into();
        let trimmed = replacement.trim();
        if !trimmed.is_empty() {
            self.fixes.push(suggestion_fix(trimmed));
        }
        self
    }

    fn with_suggestions<I, S>(mut self, suggestions: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut seen = std::collections::HashSet::new();
        for suggestion in suggestions {
            let value = suggestion.as_ref().trim();
            if !value.is_empty() && seen.insert(value.to_owned()) {
                self.fixes.push(suggestion_fix(value));
            }
        }
        self
    }
}

/// Applies validated single- or multi-range edits to the diagnostic document.
#[derive(Debug, Clone, Copy, Default)]
pub struct EditFix;

impl QuickFix for EditFix {
    fn id(&self) -> FixId {
        FixId::from(EDIT_FIX_ID)
    }

    fn present(
        &self,
        _ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        present_source_edits(fix, false)
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for EditFix {
    fn build(&self, _ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        let payload: SourceEditPayload = fix.fix_payload()?;
        fix.resolve_anchor()?;
        apply_source_edits(fix, &payload)
    }
}

/// Lazy edit fix that re-runs the inspection's analyzers before applying its
/// edits, catching changes in other indexed files (such as PHP enums or Twig
/// declarations).
pub(crate) struct RevalidatedEditFix(pub Vec<Arc<dyn ProblemAnalyzer>>);

impl QuickFix for RevalidatedEditFix {
    fn id(&self) -> FixId {
        FixId::from(REVALIDATED_EDIT_FIX_ID)
    }

    fn present(
        &self,
        _ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        present_source_edits(fix, true)
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for RevalidatedEditFix {
    fn supports_fix_all(&self) -> bool {
        false
    }

    fn build(&self, ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        ctx.check()?;
        let payload: SourceEditPayload = fix.fix_payload()?;
        fix.resolve_anchor()?;
        let code = fix
            .diagnostic
            .code
            .as_ref()
            .and_then(|value| value.as_str())
            .ok_or(HandleError::Stale)?;
        let range = fix.diagnostic_range()?;
        let expected_problem_payload = diagnostic_payload(fix.problem_payload.clone());
        let mut still_offered = false;
        for analyzer in &self.0 {
            if analyzer.analyze(ctx, &fix.document)?.iter().any(|problem| {
                problem.id.as_str() == code
                    && problem.range == range
                    && diagnostic_payload(problem.payload.clone()) == expected_problem_payload
                    && problem
                        .fixes
                        .iter()
                        .any(|bound| bound.id == self.id() && bound.payload == fix.fix_payload)
            }) {
                still_offered = true;
                break;
            }
        }
        if !still_offered {
            return Err(Box::new(HandleError::Stale));
        }
        apply_source_edits(fix, &payload)
    }
}

fn present_source_edits(
    fix: &FixContext,
    force_lazy: bool,
) -> Result<Option<FixPresentation>, BoxError> {
    let payload: SourceEditPayload = fix.fix_payload()?;
    if payload.title.is_empty() || payload.edits.is_empty() {
        return Ok(None);
    }
    let resolution = if force_lazy || payload.lazy {
        FixResolution::Lazy
    } else {
        FixResolution::Eager
    };
    Ok(Some(
        FixPresentation::quick_fix(payload.title)
            .preferred(payload.preferred)
            .resolution(resolution),
    ))
}

fn apply_source_edits(
    fix: &FixContext,
    payload: &SourceEditPayload,
) -> Result<WorkspacePlan, BoxError> {
    if payload.edits.is_empty() {
        return Err(Box::new(HandleError::Stale));
    }
    let source = fix.source();
    let mut builder = Builder::new(source);
    for edit in &payload.edits {
        let (start, end) = (edit.start as usize, edit.end as usize);
        if start > end || end > source.len() {
            return Err(Box::new(HandleError::Stale));
        }
        if start < end
            && (edit.expected.is_empty() || source.get(start..end) != Some(edit.expected.as_str()))
        {
            return Err(Box::new(HandleError::Stale));
        }
        if !edit.expected_before.is_empty()
            && !source
                .get(..start)
                .is_some_and(|before| before.ends_with(&edit.expected_before))
        {
            return Err(Box::new(HandleError::Stale));
        }
        let range = if edit.remove_line && edit.replacement.is_empty() {
            whole_line(source, start, end)
        } else {
            TextRange::new(TextSize::from(edit.start), TextSize::from(edit.end))
        };
        builder.replace_range(range, edit.replacement.clone())?;
    }
    fix.finish_builder(&builder)
}
