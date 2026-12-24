//! Revalidate the spelling against the live owner before applying it.
//! A PHP enum can change while the document containing a value stays open.
use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer};
use crate::inspections::BoundInspection;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use swlsp_ide::inspections::{SuggestionFix, suggestion_bound_fixes};
use swlsp_ide::inspections::{protocol_text_range, resolve_anchor};
use swlsp_lsp::Inspection;
use swlsp_lsp::{
    BoxError, Context, FixContext, FixId, FixPresentation, FixResolution, QuickFix, RewriteQuickFix,
};
use swlsp_lsp_protocol::CodeActionKind;
use swlsp_rewrite::{Builder, DocumentPlan, HandleError, WorkspacePlan};

use crate::script_writer::ScriptWriter;

pub(crate) const CHANGE_WRITER_CHOICE: &str = "app-script.correct-writer-choice";

#[derive(Default, Serialize, Deserialize, PartialEq)]
pub(crate) struct ChoiceCorrection {
    pub(super) field: String,
    expected: String,
    replacement: String,
}

impl ChoiceCorrection {
    pub fn new(field: &str, raw: &str, candidate: &str) -> Option<Self> {
        let quote = raw.chars().next()?;
        if !matches!(quote, '\'' | '"')
            || !raw.ends_with(quote)
            || candidate.contains([quote, '\\', '\r', '\n'])
            || (quote == '"' && (candidate.contains("#{") || candidate.contains('$')))
        {
            return None;
        }
        Some(Self {
            field: field.into(),
            expected: raw.into(),
            replacement: format!("{quote}{candidate}{quote}"),
        })
    }
}

pub(crate) const CHANGE_FILTER_CHOICE: &str = "dal.correct-filter-choice";

pub(crate) fn filter_inspection<A: DeclaredAnalyzer + 'static>(analyzer: A) -> Arc<dyn Inspection> {
    let analyzer: Arc<dyn ProblemAnalyzer> = Arc::new(analyzer);
    Arc::new(BoundInspection {
        definition: A::INSPECTION.definition(),
        analyzers: vec![analyzer.clone()],
        fixes: vec![
            Arc::new(SuggestionFix),
            Arc::new(CorrectChoice::Filter(analyzer)),
        ],
        bind: Some(Arc::new(|_, payload| suggestion_bound_fixes(payload))),
    })
}

pub(super) enum CorrectChoice {
    Writer(Arc<ScriptWriter>),
    Filter(Arc<dyn ProblemAnalyzer>),
}

impl QuickFix for CorrectChoice {
    fn id(&self) -> FixId {
        FixId::from(match self {
            Self::Writer(_) => CHANGE_WRITER_CHOICE,
            Self::Filter(_) => CHANGE_FILTER_CHOICE,
        })
    }

    fn present(
        &self,
        _ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        let correction: ChoiceCorrection = fix.fix_payload()?;
        Ok(Some(FixPresentation {
            title: format!("Use {}", correction.replacement),
            kind: Some(CodeActionKind::QUICKFIX),
            preferred: false,
            resolution: FixResolution::Lazy,
        }))
    }
    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for CorrectChoice {
    fn supports_fix_all(&self) -> bool {
        false
    }

    fn build(&self, ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        let correction: ChoiceCorrection = fix.fix_payload()?;
        let doc = &fix.document;
        let range = protocol_text_range(doc.line_index(), fix.diagnostic.range)?;
        match self {
            Self::Writer(writer) => {
                super::app_script_writer::choice::recheck(writer, ctx, fix, range, &correction)?
            }
            Self::Filter(analyzer) => {
                resolve_anchor(fix)?;
                // Repository bindings and enum declarations can both change
                // without touching the filter. Recheck the bound edit using
                // the original analyzer only when the user selects it.
                let valid = analyzer.analyze(ctx, doc)?.iter().any(|problem| {
                    problem.range == range
                        && problem.payload == fix.problem_payload
                        && problem
                            .fixes
                            .iter()
                            .any(|bound| bound.id == self.id() && bound.payload == fix.fix_payload)
                });
                if !valid {
                    return Err(HandleError::Stale.into());
                }
            }
        }
        let mut builder = Builder::new(doc.source());
        builder.replace_range(range, correction.replacement)?;
        Ok(WorkspacePlan {
            documents: vec![
                DocumentPlan::new(
                    doc.uri.clone(),
                    Some(doc.version),
                    doc.source_arc().clone(),
                    builder.finish()?,
                )
                .with_line_index(doc.line_index_arc().clone()),
            ],
            ..WorkspacePlan::default()
        })
    }
}
