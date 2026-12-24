//! Insert required writer fields as a snippet so the author chooses every
//! value. This action is never an automatic rewrite or a Fix All candidate.
pub(super) mod choice;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::json;
use swlsp_ide::inspections::{SuggestionFix, suggestion_bound_fixes};
use swlsp_lsp::{
    BoxError, CommandQuickFix, Context, FixContext, FixId, FixPresentation, FixResolution,
    Inspection, QuickFix,
};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_twig::{query, syntax::TWIG_LITERAL_HASH_ITEMS};
use swlsp_syntax::{SyntaxElement, SyntaxNode, SyntaxNodeExt};
use swlsp_twig::{is_twig_identifier, literal_properties};

use crate::diagnostics::{AppScriptWriter, DeclaredAnalyzer};
use crate::inspections::{BoundInspection, RewriteNodeFix, resolve_anchor};
use crate::script_writer::{ScriptWriter, row_target};

pub(crate) const ADD_REQUIRED_FIELDS: &str = "app-script.add-required-fields";
const TITLE: &str = "Insert missing required fields";

pub(crate) fn new_app_script_writer(analyzer: AppScriptWriter) -> Arc<dyn Inspection> {
    let mut fixes: Vec<Arc<dyn QuickFix>> = vec![Arc::new(SuggestionFix), Arc::new(RewriteNodeFix)];
    if let Some(writer) = &analyzer.0 {
        fixes.push(Arc::new(InsertFields(writer.clone())));
        fixes.push(Arc::new(super::choice::CorrectChoice::Writer(
            writer.clone(),
        )));
    }
    Arc::new(BoundInspection {
        definition: AppScriptWriter::INSPECTION.definition(),
        analyzers: vec![Arc::new(analyzer)],
        fixes,
        bind: Some(Arc::new(|_, payload| suggestion_bound_fixes(payload))),
    })
}

struct InsertFields(Arc<ScriptWriter>);

#[derive(Default, Deserialize)]
struct RequiredFields {
    entity: String,
    missing: Vec<String>,
}

impl QuickFix for InsertFields {
    fn id(&self) -> FixId {
        FixId::from(ADD_REQUIRED_FIELDS)
    }

    fn present(
        &self,
        _ctx: &Context,
        _fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        Ok(Some(FixPresentation {
            title: TITLE.to_owned(),
            kind: Some(protocol::CodeActionKind::QUICKFIX),
            preferred: false,
            resolution: FixResolution::Eager,
        }))
    }

    fn as_command(&self) -> Option<&dyn CommandQuickFix> {
        Some(self)
    }
}

impl CommandQuickFix for InsertFields {
    fn build_command(
        &self,
        ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<protocol::CommandAction>, BoxError> {
        let SyntaxElement::Node(hash) = resolve_anchor(fix)? else {
            return Ok(None);
        };
        let fields: RequiredFields = fix.problem_payload()?;
        let suggestions: Vec<String> = fix.fix_payload()?;
        let Some((offset, snippet)) = self.snippet(ctx, fix, &hash, &fields, &suggestions) else {
            return Ok(None);
        };
        let doc = &fix.document;
        let (line, character) = doc.line_index().position_utf16(offset);
        Ok(Some(protocol::CommandAction {
            title: TITLE.to_owned(),
            command: "shopware.editor.insertSnippetAtPosition".to_owned(),
            arguments: vec![
                json!(doc.uri),
                json!(line),
                json!(character),
                json!(snippet),
                json!(doc.version),
            ],
        }))
    }
}

impl InsertFields {
    fn snippet(
        &self,
        ctx: &Context,
        fix: &FixContext,
        hash: &SyntaxNode,
        fields: &RequiredFields,
        suggestions: &[String],
    ) -> Option<(u32, String)> {
        // The Twig version may still match while the PHP definition or the
        // owning app's entities.xml has changed. Recheck the bound names.
        let doc = &fix.document;
        let (target, literals) = row_target(ctx, &doc.root()?, hash)?;
        if target.delete || target.entity != fields.entity || fields.missing.is_empty() {
            return None;
        }
        let snapshot = self.0.snapshot(ctx, doc, std::iter::once(&target))?;
        let definition = snapshot.owner(&target)?;
        let properties = literal_properties(hash)?;
        let current =
            snapshot.missing_inputs(definition, &target, &literals, &properties, suggestions);
        if current != fields.missing || !current.iter().all(|name| is_twig_identifier(name)) {
            return None;
        }

        // Append before any existing trailing comma. VS Code indents
        // subsequent snippet lines relative to the insertion line.
        let items = hash.child_node_of_kind(TWIG_LITERAL_HASH_ITEMS)?;
        let last = query::list_items(&items).last()?;
        let offset = last.range_trimmed_trivia().end();
        let first = items.range_trimmed_trivia().start();
        let prefix = doc
            .source()
            .get(usize::from(hash.range_trimmed_trivia().start())..usize::from(first))?;
        let separator = if prefix.contains('\n') { ",\n" } else { ", " };
        let quote = match doc.source().as_bytes().get(usize::from(first))? {
            b'\'' => "'",
            b'"' => "\"",
            _ => "",
        };
        let mut snippet = String::new();
        for (index, name) in fields.missing.iter().enumerate() {
            let tab = index + 1;
            snippet.push_str(&format!(
                "{separator}{quote}{name}{quote}: ${{{tab}:{name}}}"
            ));
        }
        snippet.push_str("$0");
        Some((offset.into(), snippet))
    }
}
