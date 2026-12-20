//! Shared lazy action for problems reported with `Problem::with_removal`.

use std::sync::Arc;

use swlsp_lsp::{
    BoxError, Context, FixContext, FixId, FixPresentation, FixResolution, QuickFix,
    REMOVE_ELEMENT_FIX_ID, RewriteQuickFix,
};
use swlsp_lsp_protocol::CodeActionKind;
use swlsp_rewrite::{Builder, DocumentPlan, HandleError, WorkspacePlan, removal_range};
use swlsp_syntax::SyntaxNodeExt;

use super::{ProblemAnalyzer, protocol_text_range, resolve_anchor};

pub(super) struct RemoveElement(pub Vec<Arc<dyn ProblemAnalyzer>>);

impl QuickFix for RemoveElement {
    fn id(&self) -> FixId {
        FixId::from(REMOVE_ELEMENT_FIX_ID)
    }

    fn present(&self, _: &Context, fix: &FixContext) -> Result<Option<FixPresentation>, BoxError> {
        Ok(Some(FixPresentation {
            title: fix.fix_payload()?,
            kind: Some(CodeActionKind::QUICKFIX),
            preferred: true,
            resolution: FixResolution::Lazy,
        }))
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for RemoveElement {
    fn build(&self, ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        ctx.check()?;
        let node = resolve_anchor(fix)?.into_node().ok_or(HandleError::Stale)?;
        let document = &fix.document;
        let code = fix
            .diagnostic
            .code
            .as_ref()
            .and_then(|c| c.as_str())
            .ok_or(HandleError::Stale)?;
        let range = protocol_text_range(document.line_index(), fix.diagnostic.range)?;

        // The document handle cannot detect changes to another file. Require
        // the analyzer to still offer this exact removal on the same node.
        for analyzer in &self.0 {
            let current = analyzer.analyze(ctx, document)?;
            if !current.iter().any(|p| {
                p.id.as_str() == code
                    && p.range == range
                    && p.element.as_ref().is_some_and(|element| {
                        element.kind() == node.kind() && element.text_range() == node.text_range()
                    })
                    && p.fixes.iter().any(|b| {
                        b.id.as_str() == REMOVE_ELEMENT_FIX_ID && b.payload == fix.fix_payload
                    })
            }) {
                continue;
            }

            let source = document.source();
            let mut builder = Builder::new(source);
            builder.delete(&removal_range(source, node.range_trimmed_trivia())?)?;
            return Ok(WorkspacePlan {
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
            });
        }
        Err(HandleError::Stale.into())
    }
}
