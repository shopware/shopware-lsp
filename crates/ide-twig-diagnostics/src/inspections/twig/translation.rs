//! One lookup for Twig translations, with separate configuration for Shopware and Symfony.

use std::sync::Arc;

use crate::diagnostics::{
    ADMIN_SNIPPET_MISSING, AdminSnippetAnalyzer, CodeGroup, FRONTEND_SNIPPET_MISSING,
    MISSING_TRANSLATION_DOMAIN_CODE, MISSING_TRANSLATION_KEY_CODE, SharedAnalysis,
    TranslationAnalyzer,
};
use serde::{Deserialize, Serialize};
use swlsp_language::LanguageId;
use swlsp_lsp::{
    BoxError, Context, FixContext, FixId, FixPresentation, FixResolution, Inspection,
    InspectionScope, InspectionSpec, QuickFix, RewriteQuickFix, bind_fix,
};
use swlsp_lsp_protocol as protocol;
use swlsp_php::PhpIndex;
use swlsp_rewrite::{Builder, DocumentPlan, WorkspacePlan};
use swlsp_snippet::SnippetIndexer;
use swlsp_translation::Index;

use swlsp_uriutil::filepath;

use super::map_string;
use super::snippet::{CreateSnippetFix, create_snippet};
use crate::inspections::{
    BindProblems, BoundInspection, ProblemAnalyzer, SuggestionFix, resolve_anchor,
    suggestion_bound_fixes,
};

pub(crate) const ADD_TRANSLATION_FIX_ID: &str = "add-missing-translation";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct AddTranslationPayload {
    #[serde(default)]
    pub(crate) domain: String,
    #[serde(default)]
    pub(crate) key: String,
    #[serde(default)]
    pub(crate) file: String,
}

const SNIPPETS: InspectionSpec = InspectionSpec {
    id: "shopware.snippet",
    description: "Missing Administration snippets and Storefront messages absent from both snippets and Symfony translations.",
    domain: "shopware.snippets",
    scope: InspectionScope::Framework,
    languages: &[LanguageId::JavaScript, LanguageId::Twig],
    source: "shopware-lsp",
    codes: &[ADMIN_SNIPPET_MISSING, FRONTEND_SNIPPET_MISSING],
};

const TRANSLATIONS: InspectionSpec = InspectionSpec {
    id: "symfony.translation",
    description: "Translation keys and domains no translation file defines, with a fix adding the key.",
    domain: "symfony",
    scope: InspectionScope::Framework,
    languages: &[LanguageId::Php, LanguageId::Twig],
    source: "symfony",
    codes: &[
        MISSING_TRANSLATION_DOMAIN_CODE,
        MISSING_TRANSLATION_KEY_CODE,
    ],
};

/// Keep the public inspection IDs and domain switches while resolving each
/// reference once, including the domain selected by `trans_default_domain`.
pub fn new_translation_inspections(
    index: Arc<Index>,
    php_index: Option<PhpIndex>,
    snippet_index: Option<Arc<SnippetIndexer>>,
) -> [Arc<dyn Inspection>; 2] {
    let shared = SharedAnalysis::new(TranslationAnalyzer::new(
        Some(index.clone()),
        php_index,
        snippet_index.clone(),
    ));
    let mut snippets: Vec<Arc<dyn ProblemAnalyzer>> =
        vec![Arc::new(CodeGroup::new(shared.clone(), SNIPPETS.codes))];
    if let Some(index) = snippet_index {
        snippets.push(Arc::new(AdminSnippetAnalyzer(index)));
    }
    let bind = bind_translations(index.clone());
    let add: Arc<dyn QuickFix> = Arc::new(AddTranslationFix { index });
    [
        Arc::new(BoundInspection {
            definition: SNIPPETS.definition(),
            analyzers: snippets,
            fixes: vec![
                Arc::new(CreateSnippetFix),
                Arc::new(SuggestionFix),
                add.clone(),
            ],
            bind: Some(bind.clone()),
        }),
        Arc::new(BoundInspection {
            definition: TRANSLATIONS.definition(),
            analyzers: vec![Arc::new(CodeGroup::new(shared, TRANSLATIONS.codes))],
            fixes: vec![Arc::new(SuggestionFix), add],
            bind: Some(bind),
        }),
    ]
}

fn bind_translations(index: Arc<Index>) -> BindProblems {
    Arc::new(move |code, payload| {
        let mut bound = suggestion_bound_fixes(payload);
        if matches!(
            code.as_str(),
            ADMIN_SNIPPET_MISSING | FRONTEND_SNIPPET_MISSING
        ) {
            let snippet_text = map_string(payload, "snippetText");
            if !snippet_text.is_empty() {
                bound.push(create_snippet(
                    snippet_text,
                    code.as_str() == ADMIN_SNIPPET_MISSING,
                ));
            }
        }
        if !matches!(
            code.as_str(),
            MISSING_TRANSLATION_KEY_CODE | FRONTEND_SNIPPET_MISSING
        ) {
            return bound;
        }
        let domain = map_string(payload, "domain");
        let key = map_string(payload, "key");
        let Ok(insertions) = index.insertion_targets(&domain) else {
            return bound;
        };
        for insertion in insertions {
            bound.push(bind_fix(
                ADD_TRANSLATION_FIX_ID,
                AddTranslationPayload {
                    domain: domain.clone(),
                    key: key.clone(),
                    file: insertion.file,
                },
            ));
        }
        bound
    })
}

pub(crate) struct AddTranslationFix {
    pub(crate) index: Arc<Index>,
}

impl QuickFix for AddTranslationFix {
    fn id(&self) -> FixId {
        FixId::from(ADD_TRANSLATION_FIX_ID)
    }

    fn present(
        &self,
        _ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        let payload: AddTranslationPayload = fix.fix_payload()?;
        if payload.domain.is_empty() || payload.key.is_empty() || payload.file.is_empty() {
            return Ok(None);
        }
        Ok(Some(FixPresentation {
            title: format!(
                "Symfony: Add translation '{}' to {}",
                payload.key,
                filepath::base_name(&payload.file)
            ),
            kind: Some(protocol::CodeActionKind::QUICKFIX),
            preferred: false,
            resolution: FixResolution::Lazy,
        }))
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for AddTranslationFix {
    fn supports_fix_all(&self) -> bool {
        false
    }

    fn build(&self, ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        let payload: AddTranslationPayload = fix.fix_payload()?;
        resolve_anchor(fix)?;
        let wanted = filepath::clean(&payload.file);
        let Some(selected) = self
            .index
            .insertion_targets(&payload.domain)?
            .into_iter()
            .find(|insertion| filepath::clean(&insertion.file) == wanted)
        else {
            return Err("translation target is no longer writable".into());
        };
        let target_uri = swlsp_uriutil::file_uri(&selected.file);
        let target = fix.documents.resolve_document(ctx, &target_uri)?;
        let source = target.document.source();
        let Some(insertion) = swlsp_translation::insertion_for_source(
            &selected.file,
            source,
            &payload.key,
            &payload.key,
        ) else {
            return Err("translation target does not support insertion".into());
        };
        let offset = target
            .document
            .line_index()
            .offset_utf16(insertion.line, insertion.character);
        let mut builder = Builder::new(source);
        builder.insert(offset, insertion.new_text)?;
        let edits = builder.finish()?;
        Ok(WorkspacePlan {
            documents: vec![
                DocumentPlan::new(
                    target_uri,
                    target.version,
                    target.document.source_arc().clone(),
                    edits,
                )
                .with_line_index(target.document.line_index_arc().clone()),
            ],
            ..WorkspacePlan::default()
        })
    }
}
