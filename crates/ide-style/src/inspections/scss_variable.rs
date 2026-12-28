//! Unknown SCSS variable inspection.

use std::sync::Arc;

use crate::diagnostics::{
    SCSS_VARIABLE_UNKNOWN_CODE, ScssVariableAnalyzer, ScssVariableDeclarationProvider,
    ScssVariableIndexReadiness,
};
use swlsp_indexer::WorkspaceSymbolCatalog;
use swlsp_language::LanguageId;
use swlsp_lsp::{
    BoundFix, BoxError, Context, DiagnosticId, FixContext, FixId, FixPresentation, FixResolution,
    Inspection, InspectionDefinition, InspectionScope, ProblemDefinition, QuickFix,
    RewriteQuickFix,
};
use swlsp_lsp_protocol::{CodeActionKind, DiagnosticSeverity};
use swlsp_rewrite::{DocumentPlan, HandleError, WorkspacePlan};

use crate::inspections::BoundInspection;
use crate::theme_field::{empty_field, field_plan, theme_of};

pub const ADD_THEME_FIELD_FIX_ID: &str = "add-theme-field";

/// Unknown SCSS variables, checked only once the workspace symbol catalog
/// reports a complete index.
pub fn new_scss_variable(
    index: Option<Arc<swlsp_style::Index>>,
    readiness: Option<Arc<WorkspaceSymbolCatalog>>,
) -> Arc<dyn Inspection> {
    let variables = index.map(|index| index as Arc<dyn ScssVariableDeclarationProvider>);
    let readiness = readiness.map(|catalog| catalog as Arc<dyn ScssVariableIndexReadiness>);
    Arc::new(BoundInspection {
        definition: InspectionDefinition {
            id: "scss.variable".to_owned(),
            description: "Reports SCSS variables that are neither defined in the workspace nor provided by Shopware themes.",
            domain: "scss",
            scope: InspectionScope::Framework,
            languages: vec![LanguageId::Scss],
            problems: vec![ProblemDefinition {
                id: DiagnosticId::from(SCSS_VARIABLE_UNKNOWN_CODE),
                source: "scss".to_owned(),
                default_severity: DiagnosticSeverity::ERROR,
                disabled_by_default: false,
            }],
        },
        analyzers: vec![Arc::new(ScssVariableAnalyzer::new(variables, readiness))],
        fixes: vec![Arc::new(AddThemeFieldFix)],
        bind: Some(Arc::new(|_, _| {
            vec![BoundFix::new(FixId::from(ADD_THEME_FIELD_FIX_ID))]
        })),
    })
}

/// Declares the unknown variable of a theme's stylesheet as a field of its
/// `theme.json`.
struct AddThemeFieldFix;

impl AddThemeFieldFix {
    fn plan(ctx: &Context, fix: &FixContext) -> Result<Option<(String, DocumentPlan)>, BoxError> {
        let (Some(theme), Some(root)) = (theme_of(&fix.document), fix.document.root()) else {
            return Ok(None);
        };
        let start = fix.diagnostic.range.start;
        let offset = fix
            .document
            .line_index()
            .offset_utf16(start.line, start.character);
        let Some(usage) = root
            .token_at_offset(offset.into())
            .right_biased()
            .and_then(|token| token.parent())
        else {
            return Ok(None);
        };
        let Some(name) = fix
            .problem_payload
            .as_ref()
            .and_then(|payload| payload.get("variable")?.as_str())
        else {
            return Ok(None);
        };
        let field = empty_field(name, &usage);
        let plan = field_plan(ctx, fix.documents.as_ref(), &theme, &field)?;
        Ok(plan.map(|plan| (format!("Shopware: Add ${name} to theme.json"), plan)))
    }
}

impl QuickFix for AddThemeFieldFix {
    fn id(&self) -> FixId {
        FixId::from(ADD_THEME_FIELD_FIX_ID)
    }

    fn present(
        &self,
        ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        Ok(Self::plan(ctx, fix)?.map(|(title, _)| FixPresentation {
            title,
            kind: Some(CodeActionKind::QUICKFIX),
            // The name may as well be misspelled.
            preferred: false,
            resolution: FixResolution::Eager,
        }))
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for AddThemeFieldFix {
    fn supports_fix_all(&self) -> bool {
        false
    }

    fn build(&self, ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        let (_, plan) = Self::plan(ctx, fix)?.ok_or(HandleError::Stale)?;
        Ok(WorkspacePlan {
            documents: vec![plan],
            ..WorkspacePlan::default()
        })
    }
}

#[cfg(test)]
mod tests {

    use std::sync::Arc;

    use swlsp_ide::codeaction::testing::{GenerationTestHost, snapshot};
    use swlsp_lsp::DocumentResolver;

    use crate::inspections::test_support::{
        check_fix_with, fix_context, inspect, quick_fix_with_id,
    };

    use super::*;

    #[test]
    fn scss_variable_inspection_contract() {
        let definition = new_scss_variable(None, None).definition();
        assert_eq!(definition.id, "scss.variable");
        assert_eq!(definition.languages, vec![LanguageId::Scss]);
        assert_eq!(definition.problems.len(), 1);
        assert_eq!(definition.problems[0].id.0, "scss.variable.unknown");
        assert_eq!(
            definition.problems[0].default_severity,
            DiagnosticSeverity::ERROR
        );
    }

    const RESOURCES: &str = "file:///project/custom/plugins/Plant/src/Resources";

    fn empty_index() -> (tempfile::TempDir, Arc<dyn Inspection>) {
        let cache = tempfile::tempdir().unwrap();
        let index = swlsp_style::Index::new(cache.path().join("cache"), None).unwrap();
        let inspection = new_scss_variable(Some(Arc::new(index)), None);
        (cache, inspection)
    }

    /// The open `theme.json` of the theme.
    fn theme(source: &str) -> Arc<dyn DocumentResolver> {
        let uri = format!("{RESOURCES}/theme.json");
        let snapshot = snapshot(&uri, source, 3);
        Arc::new(GenerationTestHost {
            snapshots: [(uri, snapshot)].into(),
            ..GenerationTestHost::default()
        })
    }

    #[test]
    fn an_unknown_variable_becomes_a_theme_field() {
        let (_cache, inspection) = empty_index();
        let uri = format!("{RESOURCES}/app/storefront/src/scss/base.scss");
        for (source, field) in [
            (
                ".a { background: linear-gradient({|scss.variable.unknown:$leaf-color|}, #fff); }",
                r#""leaf-color": { "type": "color", "value": "", "editable": true }"#,
            ),
            (
                ".a { border-color: {|scss.variable.unknown:$leaf|}; }",
                r#""leaf": { "type": "color", "value": "", "editable": true }"#,
            ),
            (
                ".a { font-family: {|scss.variable.unknown:$leaf|}; }",
                r#""leaf": { "type": "fontFamily", "value": "", "editable": true }"#,
            ),
            (
                "@include box({|scss.variable.unknown:$leaf|});",
                r#""leaf": { "type": "text", "value": "", "editable": true }"#,
            ),
        ] {
            let presentation = check_fix_with(
                inspection.as_ref(),
                &uri,
                source,
                ADD_THEME_FIELD_FIX_ID,
                &format!(r#"{{"config": {{"fields": {{"a": {{"type": "url"}}, {field}}}}}}}"#),
                Some(theme(r#"{"config": {"fields": {"a": {"type": "url"}}}}"#)),
            );
            assert!(presentation.title.starts_with("Shopware: Add $leaf"));
            assert!(presentation.title.ends_with(" to theme.json"));
            assert!(!presentation.preferred);
        }
    }

    #[test]
    fn only_a_theme_gets_the_field() {
        let (_cache, inspection) = empty_index();
        let fix = quick_fix_with_id(inspection.as_ref(), ADD_THEME_FIELD_FIX_ID);
        for (file, theme_json) in [
            // No theme.json, a broken one, and one that lists the name for
            // something that is no variable.
            ("app/storefront/src/scss/base.scss", None),
            ("app/storefront/src/scss/base.scss", Some("{")),
            (
                "app/storefront/src/scss/base.scss",
                Some(r#"{"config": {"fields": {"leaf": {"scss": false}}}}"#),
            ),
            ("app/administration/src/a.scss", Some("{}")),
        ] {
            let document = Arc::new(swlsp_lsp::TextDocument::new(
                format!("{RESOURCES}/{file}"),
                ".a { color: $leaf; }",
                1,
            ));
            let problems = inspect(inspection.as_ref(), &document);
            let documents = theme_json.map(theme);
            let context = fix_context(&document, &problems[0], &problems[0].fixes[0], documents);
            assert!(
                fix.present(&Context::background(), &context)
                    .unwrap()
                    .is_none(),
                "{file} {theme_json:?}"
            );
        }
    }
}
