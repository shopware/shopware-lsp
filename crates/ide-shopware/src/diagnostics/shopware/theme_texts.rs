//! `label` and `helpText` in a `theme.json`, which the theme manager reads
//! from Administration snippets instead.

use std::sync::Arc;

use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionScope, InspectionSpec, Problem, TextDocument};

use super::util::warning;
use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer, inputs};
use crate::theme_texts::Themes;

pub(crate) const DEPRECATED_CODE: &str = "shopware.theme.deprecated-text";

pub(crate) struct ThemeTextAnalyzer(pub Themes);

impl DeclaredAnalyzer for ThemeTextAnalyzer {
    const INSPECTION: InspectionSpec = InspectionSpec {
        id: "shopware.theme_texts",
        description: "`label` and `helpText` translations in a `theme.json`, which Shopware 6.8 no longer shows. A fix moves them into the Administration snippet files of the theme.",
        domain: "shopware.theme",
        scope: InspectionScope::Framework,
        languages: &[LanguageId::Json],
        source: "shopware-lsp",
        codes: &[DEPRECATED_CODE],
    };
}

impl ProblemAnalyzer for ThemeTextAnalyzer {
    fn input_revision(&self, document: &TextDocument) -> Option<u64> {
        if self.0.applies(document) {
            Some(inputs(&self.0.index))
        } else {
            Some(0)
        }
    }

    fn analyze(
        &self,
        _ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        let Some(texts) = self.0.texts(document) else {
            return Ok(Vec::new());
        };
        let keys = texts.texts.keys;
        let Some(first) = keys.first() else {
            return Ok(Vec::new());
        };
        // One problem for the file: a theme can have hundreds of texts, and
        // the fix moves all of them.
        let more = match keys.len() - 1 {
            0 => String::new(),
            1 => " (and 1 more in this file)".to_owned(),
            more => format!(" (and {more} more in this file)"),
        };
        Ok(vec![warning(
            DEPRECATED_CODE,
            *first,
            format!(
                "Shopware 6.8 ignores label and helpText in theme.json{more}: the theme manager reads them from Administration snippets"
            ),
        )])
    }
}
