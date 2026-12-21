use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use swlsp_language::LanguageId;
use swlsp_lsp::{
    BoxError, CancellationToken, Context, InspectionScope, InspectionSpec, Problem, TextDocument,
};

use crate::diagnostics::test_support::document;
use crate::diagnostics::{ProblemAnalyzer, Project, ProjectAnalysis, SummaryHandle};

/// Counts summaries; documents containing `needs` ask for one.
#[derive(Default)]
struct Counting {
    revision: AtomicU64,
    summaries: AtomicUsize,
}

impl ProjectAnalysis for Counting {
    type Summary = u64;

    const INSPECTION: InspectionSpec = InspectionSpec {
        id: "test.project",
        description: "Test inspection.",
        domain: "",
        scope: InspectionScope::Framework,
        languages: &[LanguageId::Php],
        source: "test",
        codes: &[],
    };

    fn revision(&self) -> u64 {
        self.revision.load(Ordering::SeqCst)
    }

    fn summarize(&self, ctx: &Context) -> Result<u64, BoxError> {
        self.summaries.fetch_add(1, Ordering::SeqCst);
        if ctx.is_cancelled() {
            return Err(swlsp_lsp::Cancelled.into());
        }
        Ok(self.revision())
    }

    fn analyze(
        &self,
        _ctx: &Context,
        document: &Arc<TextDocument>,
        summary: &SummaryHandle<'_, Self>,
    ) -> Result<Vec<Problem>, BoxError> {
        if document.source().contains("needs") {
            summary.get()?;
        }
        Ok(Vec::new())
    }
}

fn run(project: &Project<Counting>, ctx: &Context, source: &str) -> Result<(), BoxError> {
    project
        .analyze(ctx, &document("file:///a.php", source))
        .map(|_| ())
}

#[test]
fn summaries_are_lazy_and_memoized_per_revision() {
    let project = Project::new(Counting::default());
    let ctx = Context::background();
    let summaries = || project.analysis().summaries.load(Ordering::SeqCst);

    assert!(project.workspace_paths(&ctx).is_empty());
    assert_eq!(summaries(), 0, "no closed files to report");

    run(&project, &ctx, "<?php other").unwrap();
    assert_eq!(summaries(), 0, "documents that do not ask never summarize");

    run(&project, &ctx, "<?php needs").unwrap();
    run(&project, &ctx, "<?php needs").unwrap();
    assert_eq!(summaries(), 1);

    project.analysis().revision.store(1, Ordering::SeqCst);
    assert!(project.workspace_paths(&ctx).is_empty());
    assert_eq!(
        summaries(),
        1,
        "a workspace pull must not rebuild the summary"
    );
    run(&project, &ctx, "<?php needs").unwrap();
    assert_eq!(summaries(), 2);

    // A cancelled summary is not memoized.
    project.analysis().revision.store(2, Ordering::SeqCst);
    let token = CancellationToken::new();
    token.cancel();
    assert!(run(&project, &Context::with_token(token), "<?php needs").is_err());
    run(&project, &ctx, "<?php needs").unwrap();
    assert_eq!(summaries(), 4);
}

#[derive(Default)]
struct SplitRevision {
    summary_rev: AtomicU64,
    extra_rev: AtomicU64,
    summaries: AtomicUsize,
}

impl ProjectAnalysis for SplitRevision {
    type Summary = u64;

    const INSPECTION: InspectionSpec = Counting::INSPECTION;

    fn revision(&self) -> u64 {
        self.summary_rev
            .load(Ordering::SeqCst)
            .wrapping_add(self.extra_rev.load(Ordering::SeqCst))
    }

    fn summary_revision(&self) -> u64 {
        self.summary_rev.load(Ordering::SeqCst)
    }

    fn summarize(&self, _ctx: &Context) -> Result<u64, BoxError> {
        self.summaries.fetch_add(1, Ordering::SeqCst);
        Ok(self.summary_revision())
    }

    fn analyze(
        &self,
        _ctx: &Context,
        _document: &Arc<TextDocument>,
        summary: &SummaryHandle<'_, Self>,
    ) -> Result<Vec<Problem>, BoxError> {
        summary.get()?;
        Ok(Vec::new())
    }
}

#[test]
fn summary_revision_avoids_rebuilding_summary_on_extra_input_change() {
    let project = Project::new(SplitRevision::default());
    let ctx = Context::background();
    let doc = document("file:///a.php", "<?php");
    let summaries = || project.analysis().summaries.load(Ordering::SeqCst);

    let first_input = project.input_revision(&doc);
    project.analyze(&ctx, &doc).unwrap();
    assert_eq!(summaries(), 1);

    project.analysis().extra_rev.store(1, Ordering::SeqCst);
    assert_ne!(project.input_revision(&doc), first_input);
    project.analyze(&ctx, &doc).unwrap();
    assert_eq!(
        summaries(),
        1,
        "extra input changes invalidate input_revision without rebuilding the summary"
    );

    project.analysis().summary_rev.store(1, Ordering::SeqCst);
    project.analyze(&ctx, &doc).unwrap();
    assert_eq!(summaries(), 2);
}
