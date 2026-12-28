//! Import a class that is used without its `use` declaration.
use std::sync::Arc;

use swlsp_lsp::{
    BoxError, Context, FixContext, FixId, FixPresentation, FixResolution, QuickFix, RewriteQuickFix,
};
use swlsp_lsp_phpsemantic::{ClassImport, IMPORT_CLASS_FIX_ID};
use swlsp_lsp_protocol::CodeActionKind;
use swlsp_php_rewrite::ImportPosition;
use swlsp_php_semantic::NameKind;
use swlsp_rewrite::{Builder, DocumentPlan, HandleError, WorkspacePlan};

use super::PhpFeatures;
use crate::inspections::resolve_anchor;

pub(super) struct ImportClass(pub Arc<PhpFeatures>);

impl QuickFix for ImportClass {
    fn id(&self) -> FixId {
        IMPORT_CLASS_FIX_ID.into()
    }

    fn present(
        &self,
        _ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        let ClassImport { class, only } = fix.fix_payload()?;
        Ok(Some(FixPresentation {
            title: if is_global(&class) {
                format!("Replace with '\\{class}'")
            } else {
                format!("Import '{class}'")
            },
            kind: Some(CodeActionKind::QUICKFIX),
            preferred: only,
            resolution: FixResolution::Lazy,
        }))
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for ImportClass {
    /// Every use of the class binds the same import.
    fn supports_fix_all(&self) -> bool {
        false
    }

    fn build(&self, ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        ctx.check()?;
        let ClassImport { class, .. } = fix.fix_payload()?;
        let anchor = resolve_anchor(fix)?.text_range();
        let doc = &fix.document;
        let index = self.0.index().ok_or(HandleError::Missing)?;
        let state = swlsp_lsp_phpanalysis::for_document(index, doc)?.ok_or(HandleError::Missing)?;
        let root = doc.root().ok_or(HandleError::Missing)?;
        let reference = state
            .document
            .references
            .iter()
            .find(|r| r.kind == NameKind::Class && anchor.contains_range(r.range))
            .ok_or(HandleError::Stale)?;
        let mut builder = Builder::new(doc.source());
        if is_global(&class) {
            // Shopware writes global classes with a backslash.
            builder.replace_range(reference.range, format!("\\{class}"))?;
        } else {
            let position = ImportPosition::new(&root, reference.range.start().into());
            builder.insert(position.offset, position.declaration(&class))?;
        }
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

fn is_global(class: &str) -> bool {
    !class.contains('\\')
}

#[cfg(test)]
#[path = "class_import_tests.rs"]
mod tests;
