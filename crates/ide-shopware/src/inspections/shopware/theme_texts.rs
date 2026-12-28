//! The inspection of deprecated texts in a `theme.json` and its fix, which
//! moves them into the Administration snippet files of the theme.

use std::sync::Arc;

use serde_json::Value;
use swlsp_lsp::{
    BoundFix, BoxError, Context, FixContext, FixId, FixPresentation, FixResolution, Inspection,
    QuickFix, RewriteQuickFix,
};
use swlsp_lsp_protocol::CodeActionKind;
use swlsp_rewrite::{Builder, CreateFilePlan, DocumentPlan, HandleError, WorkspacePlan};
use swlsp_theme::Snippets;
use swlsp_uriutil::{file_uri, filepath};

use super::snippet_files::missing_snippet_edits;
use crate::diagnostics::{DeclaredAnalyzer, THEME_TEXT_DEPRECATED_CODE, ThemeTextAnalyzer};
use crate::inspections::BoundInspection;
use crate::theme_texts::{Texts, Themes};

pub const MOVE_THEME_TEXTS_FIX_ID: &str = "move-theme-texts-to-snippets";

const PLUGIN_SNIPPETS: &str = "Resources/app/administration/src/snippet";
const APP_SNIPPETS: &str = "Resources/app/administration/snippet";

/// Shopware does not install an app whose snippets lack this language.
const APP_LOCALE: &str = "en-GB";

pub fn new_theme_texts(themes: Themes) -> Arc<dyn Inspection> {
    Arc::new(BoundInspection {
        definition: ThemeTextAnalyzer::INSPECTION.definition(),
        analyzers: vec![Arc::new(ThemeTextAnalyzer(themes.clone()))],
        fixes: vec![Arc::new(MoveThemeTextsFix(themes))],
        bind: Some(Arc::new(|code, _| {
            if code.as_str() == THEME_TEXT_DEPRECATED_CODE {
                vec![BoundFix::new(MOVE_THEME_TEXTS_FIX_ID)]
            } else {
                Vec::new()
            }
        })),
    })
}

struct MoveThemeTextsFix(Themes);

impl MoveThemeTextsFix {
    /// `None` when a text could get lost: its key is not certain or a snippet
    /// file has something else in its place.
    fn plan(&self, ctx: &Context, fix: &FixContext) -> Result<Option<WorkspacePlan>, BoxError> {
        let document = &fix.document;
        let Some(Texts {
            directory,
            name: Some(_),
            texts,
        }) = self.0.texts(document)
        else {
            return Ok(None);
        };
        let mut plan = WorkspacePlan::default();
        let mut theme = Builder::new(document.source());
        for range in texts.removals {
            theme.replace_range(range, "")?;
        }
        plan.documents.push(
            DocumentPlan::new(
                document.uri.clone(),
                Some(document.version),
                document.source_arc().clone(),
                theme.finish()?,
            )
            .with_line_index(document.line_index_arc().clone()),
        );

        let is_app = exists(&filepath::join(&[&directory, "manifest.xml"]));
        let snippets = filepath::join(&[
            &directory,
            &filepath::from_slash(if is_app {
                APP_SNIPPETS
            } else {
                PLUGIN_SNIPPETS
            }),
        ]);
        let file = |name: &str| filepath::join(&[&snippets, &format!("{name}.json")]);
        if is_app
            && !texts
                .snippets
                .iter()
                .any(|(locale, _)| locale == APP_LOCALE)
            && !exists(&file(APP_LOCALE))
        {
            return Ok(None);
        }
        let locales: Vec<&str> = texts
            .snippets
            .iter()
            .map(|(locale, _)| locale.as_str())
            .collect();
        for (locale, own) in &texts.snippets {
            ctx.check()?;
            let mut path = file(locale);
            if !is_app
                && !exists(&path)
                && let Some(language) = shared_language(locale, &locales)
                && exists(&file(language))
            {
                path = file(language);
            }
            if !exists(&path) {
                plan.creates.push(CreateFilePlan {
                    uri: file_uri(&path),
                    content: own.to_json(),
                });
                continue;
            }
            let Some(document) = merge(ctx, fix, &path, own)? else {
                return Ok(None);
            };
            if !document.edits.is_empty() {
                plan.documents.push(document);
            }
        }
        Ok(Some(plan))
    }
}

/// The change of the snippet file at `path` that adds what it lacks. Its own
/// texts stay: the theme manager shows them already.
fn merge(
    ctx: &Context,
    fix: &FixContext,
    path: &str,
    own: &Snippets,
) -> Result<Option<DocumentPlan>, BoxError> {
    let snapshot = fix.documents.resolve_document(ctx, &file_uri(path))?;
    let document = &snapshot.document;
    let source = document.source();
    if !serde_json::from_str::<Value>(source).is_ok_and(|existing| own.fit_into(&existing)) {
        return Ok(None);
    }
    let mut builder = Builder::new(source);
    for (range, text) in missing_snippet_edits(&own.to_json(), source).unwrap_or_default() {
        builder.replace_range(range, text)?;
    }
    Ok(Some(
        DocumentPlan::new(
            document.uri.clone(),
            snapshot.version,
            document.source_arc().clone(),
            builder.finish()?,
        )
        .with_line_index(document.line_index_arc().clone()),
    ))
}

/// The language of `locale` when no other of `locales` has it, so that a
/// file for the whole language (`de.json`) can take its texts.
fn shared_language<'a>(locale: &'a str, locales: &[&str]) -> Option<&'a str> {
    let language = |locale: &'a str| locale.split(['-', '_']).next();
    let own = language(locale)?;
    (locales
        .iter()
        .filter(|other| other.split(['-', '_']).next() == Some(own))
        .count()
        == 1)
        .then_some(own)
}

fn exists(path: &str) -> bool {
    std::path::Path::new(path).is_file()
}

impl QuickFix for MoveThemeTextsFix {
    fn id(&self) -> FixId {
        FixId::from(MOVE_THEME_TEXTS_FIX_ID)
    }

    fn present(
        &self,
        ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        Ok(self.plan(ctx, fix)?.map(|_| FixPresentation {
            title: "Shopware: Move labels and help texts to Administration snippets".to_owned(),
            kind: Some(CodeActionKind::QUICKFIX),
            preferred: true,
            resolution: FixResolution::Lazy,
        }))
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for MoveThemeTextsFix {
    fn supports_fix_all(&self) -> bool {
        false
    }

    fn build(&self, ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        Ok(self.plan(ctx, fix)?.ok_or(HandleError::Stale)?)
    }
}
