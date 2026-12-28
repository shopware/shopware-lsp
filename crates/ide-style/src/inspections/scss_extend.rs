//! The `scss.extend` inspection.

use std::sync::Arc;

use swlsp_indexer::WorkspaceSymbolCatalog;
use swlsp_language::LanguageId;
use swlsp_lsp::{
    DiagnosticId, Inspection, InspectionDefinition, InspectionScope, ProblemDefinition,
};
use swlsp_lsp_protocol::DiagnosticSeverity;

use crate::diagnostics::{
    SCSS_EXTEND_MISSING_CODE, ScssExtendAnalyzer, ScssVariableIndexReadiness,
};
use crate::inspections::BoundInspection;

/// Extended classes that do not exist, checked only once the workspace symbol
/// catalog reports a complete index.
pub fn new_scss_extend(
    styles: Option<Arc<swlsp_style::Index>>,
    readiness: Option<Arc<WorkspaceSymbolCatalog>>,
) -> Arc<dyn Inspection> {
    let readiness = readiness.map(|catalog| catalog as Arc<dyn ScssVariableIndexReadiness>);
    Arc::new(BoundInspection {
        definition: InspectionDefinition {
            id: "scss.extend".to_owned(),
            description: "Reports @extend rules whose class or placeholder no stylesheet declares.",
            domain: "scss",
            scope: InspectionScope::Framework,
            languages: vec![LanguageId::Scss],
            problems: vec![ProblemDefinition {
                id: DiagnosticId::from(SCSS_EXTEND_MISSING_CODE),
                source: "scss".to_owned(),
                default_severity: DiagnosticSeverity::ERROR,
                disabled_by_default: false,
            }],
        },
        analyzers: vec![Arc::new(ScssExtendAnalyzer::new(styles, readiness))],
        fixes: Vec::new(),
        bind: None,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use swlsp_indexer::{Indexer, ParsedFile};
    use swlsp_style::Index;

    use super::new_scss_extend;
    use crate::inspections::test_support::check_diagnostics;

    const STOREFRONT: &str = "/project/src/Resources/app/storefront/src/scss";

    fn check(files: &[(&str, &str)], fixture: &str) {
        let dir = tempfile::tempdir().unwrap();
        let index = Arc::new(Index::new(dir.path(), None).unwrap());
        for (path, source) in files {
            index
                .index(&ParsedFile::new(*path, source.as_bytes().to_vec()))
                .unwrap();
        }
        check_diagnostics(
            new_scss_extend(Some(index), None).as_ref(),
            &format!("file://{STOREFRONT}/base.scss"),
            fixture,
        );
    }

    #[test]
    fn missing_classes_and_placeholders_are_reported() {
        let bootstrap = "/project/vendor/bootstrap/scss/_a.scss";
        let own = format!("{STOREFRONT}/_own.scss");
        check(
            &[
                (
                    "/project/vendor/shopware/storefront/Resources/app/storefront/vendor/bootstrap/scss/_m.scss",
                    "@mixin media-breakpoint-up($name) {}",
                ),
                (
                    bootstrap,
                    ".btn { &-sm {} } .btn-#{$color} {} .col#{$infix}-#{$i} {}
$utilities: ('d': (property: display, class: d, values: block none));",
                ),
                (&own, "%panel {} .own {}"),
                (
                    "/project/src/Resources/app/administration/src/a.scss",
                    ".admin {}",
                ),
            ],
            ".live {} .a {
  @extend .live;
  @extend .btn;
  @extend .btn-sm;
  @extend .btn-primary;
  @extend .col-xl-9;
  @extend .d-block;
  @extend %panel;
  @extend .own;
  @extend .{|scss.extend.missing:owm|};
  @extend .{|scss.extend.missing:admin|};
  @extend {|scss.extend.missing:%own|};
  @extend .{|scss.extend.missing:panel|};
  @extend .missing !optional;
  @extend .missing-#{$a};
  @extend a:hover;
}",
        );
    }

    #[test]
    fn nothing_is_reported_without_shopware() {
        check(&[], ".a { @extend .btn; }");
    }
}
