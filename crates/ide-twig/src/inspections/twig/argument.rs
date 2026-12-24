//! Revalidate include and component corrections against the current declaration.

use std::sync::Arc;

use swlsp_lsp::{
    BoxError, Context, FixContext, FixId, FixPresentation, FixResolution, Inspection, QuickFix,
    RewriteQuickFix,
};
use swlsp_lsp_protocol::CodeActionKind;
use swlsp_php::PhpIndex;
use swlsp_rewrite::{Builder, DocumentPlan, WorkspacePlan};
use swlsp_twig::TwigIndexer;

use crate::diagnostics::{
    ArgumentEdit, ComponentPropAnalyzer, INCLUDE_FIX, IncludeAnalyzer, PROP_FIX,
};
use crate::inspections::{
    BoundInspection, DeclaredAnalyzer, ProblemAnalyzer, protocol_text_range, resolve_anchor,
};

pub fn new_include(twig: Arc<TwigIndexer>, php: Option<PhpIndex>) -> Arc<dyn Inspection> {
    argument_inspection(IncludeAnalyzer { twig, php }, INCLUDE_FIX)
}

pub fn new_component_props(
    components: Arc<swlsp_twigcomponent::Index>,
    twig: Arc<TwigIndexer>,
    php: Option<PhpIndex>,
) -> Arc<dyn Inspection> {
    argument_inspection(
        ComponentPropAnalyzer {
            components,
            twig,
            php,
        },
        PROP_FIX,
    )
}

fn argument_inspection<A: DeclaredAnalyzer + 'static>(
    analyzer: A,
    id: &'static str,
) -> Arc<dyn Inspection> {
    let analyzer = Arc::new(analyzer);
    Arc::new(BoundInspection {
        definition: A::INSPECTION.definition(),
        analyzers: vec![analyzer.clone()],
        fixes: vec![Arc::new(ArgumentFix { analyzer, id })],
        bind: None,
    })
}

struct ArgumentFix {
    analyzer: Arc<dyn ProblemAnalyzer>,
    id: &'static str,
}

impl QuickFix for ArgumentFix {
    fn id(&self) -> FixId {
        self.id.into()
    }

    fn present(&self, _: &Context, fix: &FixContext) -> Result<Option<FixPresentation>, BoxError> {
        let edit: ArgumentEdit = fix.fix_payload()?;
        Ok(Some(FixPresentation {
            title: edit.title,
            kind: Some(CodeActionKind::QUICKFIX),
            preferred: false,
            resolution: FixResolution::Lazy,
        }))
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for ArgumentFix {
    // Each suggestion is a choice about the value to pass to the template.
    fn supports_fix_all(&self) -> bool {
        false
    }

    fn build(&self, ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        resolve_anchor(fix)?;
        let document = &fix.document;
        let range = protocol_text_range(document.line_index(), fix.diagnostic.range)?;
        let current = self
            .analyzer
            .analyze(ctx, document)?
            .into_iter()
            .any(|problem| {
                problem.range == range
                    && problem.payload == fix.problem_payload
                    && problem
                        .fixes
                        .iter()
                        .any(|bound| bound.id == self.id() && bound.payload == fix.fix_payload)
            });
        if !current {
            return Err("argument or target declaration changed".into());
        }
        let edit: ArgumentEdit = fix.fix_payload()?;
        let mut builder = Builder::new(document.source());
        builder.replace_range(edit.range, edit.replacement)?;
        Ok(WorkspacePlan {
            documents: vec![
                DocumentPlan::new(
                    document.uri.clone(),
                    Some(document.version),
                    document.source_arc().clone(),
                    builder.finish()?,
                )
                .with_line_index(document.line_index_arc().clone()),
            ],
            ..WorkspacePlan::default()
        })
    }
}
