//! The `scss.import` inspection.

use std::sync::Arc;

use serde_json::{Map, Value};
use swlsp_language::LanguageId;
use swlsp_lsp::{
    BoundFix, DiagnosticId, Inspection, InspectionDefinition, InspectionScope, ProblemDefinition,
};
use swlsp_lsp_protocol::DiagnosticSeverity;

use crate::diagnostics::{
    SCSS_IMPORT_EXTENSION_CODE, SCSS_IMPORT_MISSING_CODE, ScssImportExtensionAnalyzer,
    ScssImportMissingAnalyzer,
};
use crate::inspections::{BindProblems, BoundInspection, RewriteNodeFix, rewrite_node_bound_fixes};

pub fn new_scss_import(project_root: impl Into<String>) -> Arc<dyn Inspection> {
    let bind: BindProblems = Arc::new(
        |_: &DiagnosticId, payload: &Map<String, Value>| -> Vec<BoundFix> {
            rewrite_node_bound_fixes(payload)
        },
    );
    Arc::new(BoundInspection {
        definition: InspectionDefinition {
            id: "scss.import".to_owned(),
            description: "Imports of stylesheets that do not exist, and Administration SCSS importing a shared `~scss` resource with its file extension.",
            domain: "scss",
            scope: InspectionScope::Framework,
            languages: vec![LanguageId::Scss],
            problems: vec![
                ProblemDefinition {
                    id: DiagnosticId::from(SCSS_IMPORT_EXTENSION_CODE),
                    source: "scss".to_owned(),
                    default_severity: DiagnosticSeverity::WARNING,
                    disabled_by_default: false,
                },
                ProblemDefinition {
                    id: DiagnosticId::from(SCSS_IMPORT_MISSING_CODE),
                    source: "scss".to_owned(),
                    default_severity: DiagnosticSeverity::ERROR,
                    disabled_by_default: false,
                },
            ],
        },
        analyzers: vec![
            Arc::new(ScssImportExtensionAnalyzer),
            Arc::new(ScssImportMissingAnalyzer::new(project_root)),
        ],
        fixes: vec![Arc::new(RewriteNodeFix)],
        bind: Some(bind),
    })
}

#[cfg(test)]
mod tests {
    use super::new_scss_import;
    use crate::inspections::REWRITE_NODE_FIX_ID;
    use crate::inspections::test_support::{check_diagnostics, check_fix};

    const URI: &str = "file:///project/src/Resources/app/administration/src/module/a/a.scss";

    #[test]
    fn shared_resources_are_imported_without_their_extension() {
        let inspection = new_scss_import("/project");
        check_diagnostics(
            inspection.as_ref(),
            URI,
            "@import {|scss.import.extension:\"~scss/variables.scss\"|};\n@import '~scss/mixins', {|scss.import.extension:'~scss/global.scss'|};\n@import \"package/local.scss\";\n@import \"~scss/variables\";\n@use \"~scss/other.scss\";\n.a { background: url(\"~scss/image.scss\"); }\n",
        );
        for (before, after) in [
            (
                "@import {|scss.import.extension:\"~scss/variables.scss\"|};\n",
                "@import \"~scss/variables\";\n",
            ),
            (
                "@import {|scss.import.extension:'~scss/a.scss/b.scss'|};\n",
                "@import '~scss/a.scss/b';\n",
            ),
        ] {
            let presentation =
                check_fix(inspection.as_ref(), URI, before, REWRITE_NODE_FIX_ID, after);
            assert!(presentation.preferred);
            assert_eq!(presentation.title, "Remove the .scss extension");
        }
        // The alias only exists in the Administration.
        check_diagnostics(
            inspection.as_ref(),
            "file:///project/src/Resources/app/storefront/src/scss/base.scss",
            "@import \"~scss/variables.scss\";\n",
        );
    }

    #[test]
    fn imports_that_lead_to_no_file_are_reported() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().to_string_lossy().into_owned();
        const ADMIN: &str = "Resources/app/administration/src";
        const STOREFRONT: &str = "custom/A/src/Resources/app/storefront/src/scss";
        for file in [
            &format!("src/Administration/{ADMIN}/app/assets/scss/variables.scss"),
            &format!("{STOREFRONT}/layout/_header.scss"),
            "custom/A/src/Resources/app/storefront/vendor/lib/a.scss",
            "custom/A/src/Resources/theme.json",
        ] {
            let path = std::path::Path::new(&root).join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let theme =
                r#"{"style": [{"base.scss": {"resolve": {"vendor": "app/storefront/vendor"}}}]}"#;
            std::fs::write(path, theme).unwrap();
        }
        let inspection = new_scss_import(root.clone());
        let check = |file: &str, source: &str| {
            let path = std::path::Path::new(&root).join(file);
            let uri = swlsp_uriutil::file_uri(&path.to_string_lossy());
            check_diagnostics(inspection.as_ref(), &uri, source);
        };
        check(
            &format!("{STOREFRONT}/base.scss"),
            "@use 'sass:math';
@import 'layout/header', {|scss.import.missing:'layout/heade'|};
@import {|scss.import.missing:'variables'|};
@import {|scss.import.missing:'./layout/none.scss'|};
@import {|scss.import.missing:'../none/none'|};
@include meta.load-css({|scss.import.missing:'layout/none'|});
@import '~vendor/lib/a', {|scss.import.missing:'~vendor/lib/b'|};
@import '~vendor/not-installed/a', '~unknown/a', 'unknown/a';
@import '../node_modules/lib/a', '../dist/a';
@import 'layout/none.css', '//example.com/a', 'https://example.com/a', '/a';
@import 'layout/none' screen;
@import 'layout/#{$name}';
",
        );
        check(
            &format!("custom/A/src/{ADMIN}/a.scss"),
            "@import '~scss/variables', {|scss.import.missing:'~scss/variable'|};
@import 'package', '~package/a';
@use {|scss.import.missing:'./a.css'|};
",
        );
        check(
            "a.scss",
            "@import 'layout/a', {|scss.import.missing:'./b'|};",
        );
    }
}
