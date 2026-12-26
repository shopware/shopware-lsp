//! Replace a misspelled class name with the class it most likely means.
use std::sync::Arc;

use swlsp_lsp::{
    BoxError, Context, FixContext, FixId, FixPresentation, FixResolution, QuickFix, RewriteQuickFix,
};
use swlsp_lsp_phpanalysis::State;
use swlsp_lsp_phpsemantic::{CORRECT_CLASS_FIX_ID, ClassCorrection};
use swlsp_lsp_protocol::CodeActionKind;
use swlsp_parser_php::query;
use swlsp_parser_php::syntax::PHP_NAMESPACE;
use swlsp_php_resolver::{ImportKind, parse_use_declaration};
use swlsp_php_rewrite::Editor;
use swlsp_php_semantic::NameKind;
use swlsp_rewrite::{DocumentPlan, Edit, HandleError, WorkspacePlan};
use swlsp_syntax::{SyntaxNode, TextRange};
use swlsp_textutil::{eq_ignore_case, lowercase};

use super::PhpFeatures;
use crate::inspections::resolve_anchor;

pub(super) struct CorrectClassName(pub Arc<PhpFeatures>);

impl QuickFix for CorrectClassName {
    fn id(&self) -> FixId {
        CORRECT_CLASS_FIX_ID.into()
    }

    fn present(
        &self,
        _ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        let correction: ClassCorrection = fix.fix_payload()?;
        Ok(Some(FixPresentation {
            title: format!("Replace with '{}'", correction.label),
            kind: Some(CodeActionKind::QUICKFIX),
            preferred: true,
            resolution: FixResolution::Lazy,
        }))
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for CorrectClassName {
    /// Every use of a misspelled import binds the same correction.
    fn supports_fix_all(&self) -> bool {
        false
    }

    fn build(&self, ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        ctx.check()?;
        let correction: ClassCorrection = fix.fix_payload()?;
        let range = resolve_anchor(fix)?.text_range();
        let doc = &fix.document;
        let index = self.0.index().ok_or(HandleError::Missing)?;
        let state = swlsp_lsp_phpanalysis::for_document(index, doc)?.ok_or(HandleError::Missing)?;
        let root = doc.root().ok_or(HandleError::Missing)?;
        let edits = Rewrite {
            source: doc.source(),
            root: &root,
            state: &state,
            class: &correction.class,
        }
        .edits(range)?;
        Ok(WorkspacePlan {
            documents: vec![
                DocumentPlan::new(
                    doc.uri.clone(),
                    Some(doc.version),
                    doc.source_arc().clone(),
                    edits,
                )
                .with_line_index(doc.line_index_arc().clone()),
            ],
            ..WorkspacePlan::default()
        })
    }
}

struct Rewrite<'a> {
    source: &'a str,
    root: &'a SyntaxNode,
    state: &'a State,
    /// The fully qualified class to refer to.
    class: &'a str,
}

impl Rewrite<'_> {
    fn edits(&self, anchor: TextRange) -> Result<Vec<Edit>, BoxError> {
        let document = &self.state.document;
        let reference = document
            .references
            .iter()
            .find(|r| r.kind == NameKind::Class && anchor.contains_range(r.range))
            .ok_or(HandleError::Stale)?;
        let old = reference
            .qualified_names()
            .first()
            .ok_or(HandleError::Stale)?
            .trim_matches('\\');
        let written = &self.source[reference.range];
        let imports = &document
            .scopes
            .get(reference.scope as usize)
            .ok_or(HandleError::Stale)?
            .imports
            .classes;
        // Editor and the import list below look at the whole file.
        let single_namespace = query::nodes(self.root, &[PHP_NAMESPACE]).len() <= 1;
        let mut editor = Editor::new(self.source, single_namespace.then_some(self.root));

        if single_namespace
            && imports.contains_key(lowercase(written).as_str())
            && self.correct_import(&mut editor, written, old)?
        {
            return Ok(editor.finish()?);
        }
        let replacement = if written.contains('\\') {
            corrected_spelling(written, old, self.class)
                .unwrap_or_else(|| format!("\\{}", self.class))
        } else {
            editor.class_reference(self.class)?
        };
        editor.replace_range(reference.range, replacement)?;
        Ok(editor.finish()?)
    }

    /// Corrects the `use` item that imports `old` as `alias`. When the import
    /// has no alias of its own, a new short name changes in every use too.
    /// Changes nothing when the new short name is taken.
    fn correct_import(
        &self,
        editor: &mut Editor<'_>,
        alias: &str,
        old: &str,
    ) -> Result<bool, BoxError> {
        let Some((item, explicit)) = query::use_declarations(self.root)
            .iter()
            .filter_map(query::use_items)
            .flat_map(|list| list.items)
            .find_map(|item| {
                let imports = parse_use_declaration(&item.text);
                let [import] = imports.as_slice() else {
                    return None;
                };
                (import.kind == ImportKind::Class
                    && eq_ignore_case(&import.alias, alias)
                    && eq_ignore_case(import.target.trim_matches('\\'), old))
                .then(|| (item.name_range, item.range.end() > item.name_range.end()))
            })
        else {
            return Ok(false);
        };
        let Some(target) = corrected_spelling(&self.source[item], old, self.class) else {
            return Ok(false);
        };
        let short = short_name(self.class);
        if !explicit && !eq_ignore_case(short, alias) {
            let Some(uses) = self.uses(alias, short) else {
                return Ok(false);
            };
            for range in uses {
                editor.replace_range(range, short)?;
            }
        }
        editor.replace_range(item, target)?;
        Ok(true)
    }

    /// Every use of the import `alias`, or `None` when it cannot be renamed
    /// to `short`: the name is taken, or the alias also prefixes other names.
    fn uses(&self, alias: &str, short: &str) -> Option<Vec<TextRange>> {
        let document = &self.state.document;
        let taken = document.scopes.iter().any(|scope| {
            scope
                .imports
                .classes
                .contains_key(lowercase(short).as_str())
        }) || document
            .symbols
            .iter()
            .any(|symbol| symbol.is_class_like() && eq_ignore_case(&symbol.name, short));
        if taken {
            return None;
        }
        let mut uses = Vec::new();
        let mut renamable = true;
        swlsp_php::visit_class_sites(document, self.root, self.source, |site| {
            let spelling = &self.source[site.range];
            if eq_ignore_case(spelling, alias) {
                uses.push(site.range);
            } else if site.imported
                && spelling
                    .split_once('\\')
                    .is_some_and(|(head, _)| eq_ignore_case(head, alias))
            {
                renamable = false;
            } else if !site.imported && eq_ignore_case(spelling, short) {
                // The current namespace has a class of that name.
                renamable = false;
            }
        });
        uses.sort_by_key(|range| range.start());
        uses.dedup();
        renamable.then_some(uses)
    }
}

/// `written` resolves to `old`; the same way of writing it for `new`. `None`
/// when the part of `old` that is not written differs.
fn corrected_spelling(written: &str, old: &str, new: &str) -> Option<String> {
    let name = written.trim_start_matches('\\');
    let lead = &written[..written.len() - name.len()];
    // An imported namespace replaces the first segment: compare from the
    // first segment that is spelled as resolved.
    let (alias, tail) = if ends_with_name(old, name) {
        ("", name)
    } else {
        let (_, tail) = name.split_once('\\')?;
        if !ends_with_name(old, tail) {
            return None;
        }
        (&name[..name.len() - tail.len()], tail)
    };
    let hidden = old.get(..old.len() - tail.len())?;
    let start = new.get(..hidden.len())?;
    eq_ignore_case(start, hidden).then(|| format!("{lead}{alias}{}", &new[hidden.len()..]))
}

fn ends_with_name(class: &str, name: &str) -> bool {
    class
        .len()
        .checked_sub(name.len())
        .and_then(|start| Some((class.get(..start)?, class.get(start..)?)))
        .is_some_and(|(before, end)| {
            (before.is_empty() || before.ends_with('\\')) && eq_ignore_case(end, name)
        })
}

fn short_name(class: &str) -> &str {
    class.rsplit('\\').next().unwrap_or(class)
}

#[cfg(test)]
#[path = "class_name_tests.rs"]
mod tests;
