//! Revalidate the reported match before modifying the current source.
use super::PhpFeatures;
use crate::inspections::resolve_anchor;
use std::sync::Arc;
use swlsp_lsp::{
    BoxError, Context, FixContext, FixId, FixPresentation, FixResolution, QuickFix, RewriteQuickFix,
};
use swlsp_lsp_phpsemantic::{ADD_ARMS, REMOVE_ARM};
use swlsp_lsp_protocol::CodeActionKind;
use swlsp_parser_php::syntax::{
    PHP_MATCH_ARM, TK_CLOSE_BRACE, TK_COMMA, TK_LINE_BREAK, TK_OPEN_BRACE, TK_WHITESPACE,
};
use swlsp_rewrite::{Builder, DocumentPlan, HandleError, WorkspacePlan};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

pub(super) enum MatchFix {
    Add(Arc<PhpFeatures>),
    Remove(Arc<PhpFeatures>),
}

impl QuickFix for MatchFix {
    fn id(&self) -> FixId {
        match self {
            Self::Add(_) => ADD_ARMS,
            Self::Remove(_) => REMOVE_ARM,
        }
        .into()
    }
    fn present(
        &self,
        ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        ctx.check()?;
        let title = match self {
            Self::Add(_) => "Add missing match arms",
            Self::Remove(_) => "Remove duplicate match arm",
        };
        if !fix.document.parse_errors().is_empty() {
            return Ok(None);
        }
        Ok(Some(FixPresentation {
            title: title.into(),
            kind: Some(CodeActionKind::QUICKFIX),
            preferred: false,
            resolution: FixResolution::Lazy,
        }))
    }
    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for MatchFix {
    fn supports_fix_all(&self) -> bool {
        false
    }
    fn build(&self, ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        let doc = &fix.document;
        let anchor = resolve_anchor(fix)?;
        let node = anchor.as_node().ok_or(HandleError::Stale)?;
        let features = match self {
            Self::Add(f) | Self::Remove(f) => f,
        };
        let problem = features
            .analyze(ctx, doc)?
            .into_iter()
            .find(|p| {
                p.element.as_ref() == Some(&anchor) && p.fixes.iter().any(|f| f.id == self.id())
            })
            .ok_or(HandleError::Stale)?;
        let mut builder = Builder::new(doc.source());
        match self {
            Self::Remove(_) => {
                let end = following_comma(node).unwrap_or(node.text_range().end());
                builder.replace_range(TextRange::new(node.text_range().start(), end), "")?;
            }
            Self::Add(_) => {
                if problem.payload != fix.problem_payload {
                    return Err(HandleError::Stale.into());
                }
                let cases = problem
                    .payload
                    .as_ref()
                    .and_then(|p| p.get("missing"))
                    .and_then(|v| v.as_array())
                    .ok_or(HandleError::Stale)?;
                let cases: Vec<_> = cases.iter().filter_map(|v| v.as_str()).collect();
                add_arms(&mut builder, node, doc.source(), &cases)?;
            }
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

fn following_comma(arm: &SyntaxNode) -> Option<TextSize> {
    let next = arm
        .siblings_with_tokens(swlsp_syntax::rowan::Direction::Next)
        .skip(1)
        .find(|e| !matches!(e.kind(), TK_WHITESPACE | TK_LINE_BREAK))?;
    (next.kind() == TK_COMMA).then(|| next.text_range().end())
}

fn indent(source: &str, at: TextSize) -> &str {
    let line = source[..usize::from(at)]
        .rsplit('\n')
        .next()
        .unwrap_or_default();
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

fn add_arms(
    builder: &mut Builder,
    node: &SyntaxNode,
    source: &str,
    cases: &[&str],
) -> Result<(), BoxError> {
    let open = node
        .child_token_of_kind(TK_OPEN_BRACE)
        .ok_or(HandleError::Stale)?
        .text_range()
        .end();
    let close = node
        .child_token_of_kind(TK_CLOSE_BRACE)
        .ok_or(HandleError::Stale)?
        .text_range()
        .start();
    let last = node.children().filter(|n| n.kind() == PHP_MATCH_ARM).last();
    let (at, mut text) = match last.as_ref() {
        Some(arm) => match following_comma(arm) {
            Some(end) => (end, String::new()),
            None => (arm.text_range().end(), ",".to_owned()),
        },
        None => (open, String::new()),
    };
    let multiline = source[usize::from(open)..usize::from(close)].contains('\n');
    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let base = indent(source, close);
    let padding = last
        .as_ref()
        .map(|arm| indent(source, arm.range_trimmed_trivia().start()))
        .filter(|s| s.len() > base.len())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{base}    "));
    for case in cases {
        if multiline {
            text.push_str(newline);
            text.push_str(&padding);
        } else {
            text.push(' ');
        }
        text.push_str(case);
        text.push_str(" => throw new \\UnhandledMatchError(),");
    }
    if !multiline && last.is_none() && !source[usize::from(at)..usize::from(close)].starts_with(' ')
    {
        text.push(' ');
    }
    builder.insert(at.into(), text)?;
    Ok(())
}
