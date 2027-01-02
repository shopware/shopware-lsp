//! Insert the required fields of a created entity as a snippet, so the
//! author chooses every value.
use std::sync::Arc;

use serde::Deserialize;
use serde_json::json;
use swlsp_ide::inspections::{SuggestionFix, suggestion_bound_fixes};
use swlsp_lsp::{
    BoxError, CommandQuickFix, Context, FixContext, FixId, FixPresentation, FixResolution,
    Inspection, QuickFix, TextDocument,
};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_php::{query as php, syntax::PHP_MEMBER_CALL};
use swlsp_syntax::{SyntaxElement, SyntaxNode, SyntaxNodeExt};

use crate::dal_criteria::php::name_context;
use crate::dal_write::{PhpWriter, Write};
use crate::diagnostics::{DalWriteAnalyzer, DeclaredAnalyzer, ProblemAnalyzer};
use crate::inspections::{BoundInspection, RewriteNodeFix, resolve_anchor};

pub(crate) const ADD_ENTITY_FIELDS: &str = "shopware.dal.add-required-fields";
const TITLE: &str = "Insert missing required fields";

pub(crate) fn new_dal_write(analyzer: DalWriteAnalyzer) -> Arc<dyn Inspection> {
    let mut fixes: Vec<Arc<dyn QuickFix>> = vec![Arc::new(SuggestionFix), Arc::new(RewriteNodeFix)];
    if let Some(writer) = &analyzer.0 {
        fixes.push(Arc::new(InsertFields(writer.clone())));
    }
    let analyzer: Arc<dyn ProblemAnalyzer> = Arc::new(analyzer);
    fixes.push(Arc::new(super::choice::CorrectChoice::Filter(
        analyzer.clone(),
    )));
    Arc::new(BoundInspection {
        definition: DalWriteAnalyzer::INSPECTION.definition_with_rules(DalWriteAnalyzer::RULES),
        analyzers: vec![analyzer],
        fixes,
        bind: Some(Arc::new(|_, payload| suggestion_bound_fixes(payload))),
    })
}

/// The editor command that inserts a snippet, bound to the document version.
pub(super) fn insert_snippet(
    title: &str,
    document: &TextDocument,
    offset: u32,
    snippet: &str,
) -> protocol::CommandAction {
    let (line, character) = document.line_index().position_utf16(offset);
    protocol::CommandAction {
        title: title.to_owned(),
        command: "shopware.editor.insertSnippetAtPosition".to_owned(),
        arguments: vec![
            json!(document.uri),
            json!(line),
            json!(character),
            json!(snippet),
            json!(document.version),
        ],
    }
}

struct InsertFields(PhpWriter);

#[derive(Default, Deserialize)]
struct RequiredFields {
    entity: String,
    missing: Vec<String>,
}

impl QuickFix for InsertFields {
    fn id(&self) -> FixId {
        FixId::from(ADD_ENTITY_FIELDS)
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
        let SyntaxElement::Node(array) = resolve_anchor(fix)? else {
            return Ok(None);
        };
        let fields: RequiredFields = fix.problem_payload()?;
        let corrections: Vec<String> = fix.fix_payload()?;
        Ok(self
            .snippet(ctx, &fix.document, &array, &fields, &corrections)
            .map(|(offset, snippet)| insert_snippet(TITLE, &fix.document, offset, &snippet)))
    }
}

impl InsertFields {
    fn snippet(
        &self,
        ctx: &Context,
        document: &TextDocument,
        array: &SyntaxNode,
        fields: &RequiredFields,
        corrections: &[String],
    ) -> Option<(u32, String)> {
        // The definition can have changed since the problem was reported.
        let write = array
            .ancestors()
            .filter(|node| node.kind() == PHP_MEMBER_CALL)
            .find_map(|call| Write::at(&call))?;
        let row = write.creation(write.rows.iter().find(|row| *row == array)?)?;
        let snapshot = self.0.snapshot(ctx)?;
        let definitions = &snapshot.definitions;
        let names = name_context(&document.root()?);
        let definition = self.0.owner(ctx, document, &names, &write, definitions)?;
        if definition.name != fields.entity
            || row.missing(corrections, definition, definitions) != fields.missing
        {
            return None;
        }

        // Append before any existing trailing comma. The editor indents
        // subsequent snippet lines relative to the insertion line.
        let items = php::array_items(array);
        let last = items.last()?.range_trimmed_trivia();
        let first = items.first()?.range_trimmed_trivia();
        let prefix = document
            .source()
            .get(usize::from(array.range_trimmed_trivia().start())..usize::from(first.start()))?;
        let separator = if prefix.contains('\n') { ",\n" } else { ", " };
        let mut snippet = String::new();
        for (index, name) in fields.missing.iter().enumerate() {
            let tab = index + 1;
            snippet.push_str(&format!("{separator}'{name}' => ${{{tab}:\\${name}}}"));
        }
        snippet.push_str("$0");
        Some((last.end().into(), snippet))
    }
}
