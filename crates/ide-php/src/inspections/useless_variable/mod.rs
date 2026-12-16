//! A local assignment immediately followed by a return of the same variable.

mod scope;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use swlsp_language::LanguageId;
use swlsp_lsp::{
    BoxError, Context, DiagnosticId, FixContext, FixId, FixPresentation, FixResolution, Inspection,
    InspectionDefinition, InspectionScope, Problem, ProblemDefinition, ProblemReporter, QuickFix,
    RewriteQuickFix, TextDocument, bind_fix,
};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_php::{query, syntax::*};
use swlsp_rewrite::{Builder, DocumentPlan, HandleError, WorkspacePlan};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, Tree};

use super::resolve_anchor;
use scope::Scopes;

const CODE: &str = "php.uselessVariable";
const FIX: &str = "php.return-expression-directly";

pub(crate) struct UselessVariable;

impl Inspection for UselessVariable {
    fn definition(&self) -> InspectionDefinition {
        InspectionDefinition {
            id: "php.useless_variable".to_owned(),
            description: "Reports a local variable assigned immediately before it is returned.",
            domain: "php",
            scope: InspectionScope::Language,
            languages: vec![LanguageId::Php],
            problems: vec![ProblemDefinition {
                id: DiagnosticId::from(CODE),
                source: "shopware-php".to_owned(),
                default_severity: protocol::DiagnosticSeverity::HINT,
                disabled_by_default: false,
            }],
        }
    }

    fn input_revision(&self, _: &TextDocument) -> Option<u64> {
        Some(0)
    }

    fn quick_fixes(&self) -> Vec<Arc<dyn QuickFix>> {
        vec![Arc::new(ReturnDirectly)]
    }

    fn inspect(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
        reporter: &mut dyn ProblemReporter,
    ) -> Result<(), BoxError> {
        let Some(tree) = document
            .tree()
            .filter(|_| document.parse_errors().is_empty())
        else {
            return Ok(());
        };
        let mut scopes = Scopes::default();
        for stmt in tree
            .root()
            .descendants()
            .filter(|n| n.kind() == PHP_RETURN_STATEMENT)
        {
            ctx.check()?;
            let Some(pair) = Pair::find(tree, &stmt) else {
                continue;
            };
            if !scopes.can_inline(ctx, &stmt, &pair)? {
                continue;
            }
            reporter.report(
                Problem {
                    id: DiagnosticId::from(CODE),
                    range: pair.variable,
                    element: Some(stmt.into()),
                    message: format!(
                        "Return the expression directly instead of assigning it to {}",
                        pair.name
                    ),
                    tags: vec![protocol::DiagnosticTag::UNNECESSARY],
                    fixes: vec![bind_fix(FIX, &pair.name)],
                    ..Problem::default()
                }
                .with_payload(&pair.name)?,
            )?;
        }
        Ok(())
    }
}

struct Pair<'a> {
    name: String,
    variable: TextRange,
    value: TextRange,
    comment: &'a str,
}

impl<'a> Pair<'a> {
    fn find(tree: &'a Tree, stmt: &SyntaxNode) -> Option<Self> {
        if stmt.kind() != PHP_RETURN_STATEMENT {
            return None;
        }
        let returned = query::direct_child(stmt, PHP_VARIABLE)?;
        // A tag boundary or inline HTML between statements is significant.
        let previous = stmt.prev_sibling_or_token()?.into_node()?;
        let (name, expression) = query::simple_assignment(&previous)?;
        let variable = expression.prev_sibling()?.range_trimmed_trivia();
        if name == "$"
            || tree.text(returned.range_trimmed_trivia()) != name
            || tree.text(variable) != name
        {
            return None;
        }

        let value = expression.range_trimmed_trivia();
        let end = previous.child_token_of_kind(TK_SEMICOLON)?;
        let keyword = stmt.child_token_of_kind(TK_KEYWORD)?;
        let semicolon = stmt.child_token_of_kind(TK_SEMICOLON)?;
        let between = |start, end| tree.text(TextRange::new(start, end)).trim();
        // Leave annotated assignments and comments inside either statement alone.
        // Comments in the gap stay above the return unless they refer to the local.
        if !between(previous.text_range().start(), variable.start()).is_empty()
            || between(variable.end(), value.start()) != "="
            || !between(value.end(), end.text_range().start()).is_empty()
            || between(keyword.text_range().end(), semicolon.text_range().start()) != name
        {
            return None;
        }
        let comment = tree
            .text(TextRange::new(
                end.text_range().end(),
                keyword.text_range().start(),
            ))
            .trim_start();
        if comment.contains(&name)
            || ["@var", "@phpstan-var", "@psalm-var"]
                .iter()
                .any(|tag| comment.contains(tag))
        {
            return None;
        }
        // A line break around the equals sign or a moved comment can shift __LINE__.
        let prefix = tree.text(TextRange::new(variable.start(), value.start()));
        if (prefix.contains(['\n', '\r']) || comment.contains(['\n', '\r']))
            && expression.descendants().any(|n| {
                n.kind() == PHP_NAME
                    && tree
                        .text(n.range_trimmed_trivia())
                        .eq_ignore_ascii_case("__LINE__")
            })
        {
            return None;
        }
        Some(Self {
            name,
            variable,
            value,
            comment,
        })
    }
}

struct ReturnDirectly;

impl QuickFix for ReturnDirectly {
    fn id(&self) -> FixId {
        FixId::from(FIX)
    }

    fn present(&self, _: &Context, fix: &FixContext) -> Result<Option<FixPresentation>, BoxError> {
        let name: String = fix.fix_payload()?;
        Ok(Some(FixPresentation {
            title: format!("Return expression directly without '{name}'"),
            kind: Some(protocol::CodeActionKind::QUICKFIX),
            preferred: true,
            resolution: FixResolution::Lazy,
        }))
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for ReturnDirectly {
    fn build(&self, ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        let stmt = resolve_anchor(fix)?.into_node().ok_or(HandleError::Stale)?;
        let document = &fix.document;
        let tree = document
            .tree()
            .filter(|_| document.parse_errors().is_empty())
            .ok_or(HandleError::Stale)?;
        let pair = Pair::find(tree, &stmt).ok_or(HandleError::Stale)?;
        if pair.name != fix.fix_payload::<String>()?
            || !Scopes::default().can_inline(ctx, &stmt, &pair)?
        {
            return Err(HandleError::Stale.into());
        }

        // Leave the expression in place, including any internal comments and line breaks.
        let mut builder = Builder::new(document.source());
        builder.replace_range(
            TextRange::new(pair.variable.start(), pair.value.start()),
            format!("{}return ", pair.comment),
        )?;
        builder.replace_range(
            TextRange::new(pair.value.end(), stmt.text_range().end()),
            ";",
        )?;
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
