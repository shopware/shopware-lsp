//! Validate writer payloads independently of sync operation and permission checks.
mod choice;
mod required;
mod value;

use serde_json::json;
use std::sync::Arc;
use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionScope, InspectionSpec, Problem, TextDocument};
use swlsp_shopware_dal::FieldPath;
use swlsp_syntax::TextRange;
use swlsp_twig::{
    InvalidWriterInput, LiteralResolver, WriterInput, WriterRow, literal_properties,
    script_writer_payloads,
};

use super::{dal_field::field_problem, util::warning};
use crate::dal_criteria::check::{PathCheck, check_path};
use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer};
use crate::script_writer::{ScriptWriter, WriterSnapshot, is_writer_script, writable};

const UNKNOWN: &str = "app_script.unknown-writer-field";
const PAYLOAD: &str = "app_script.invalid-writer-payload";
const VALUE: &str = "app_script.invalid-writer-value";
const CHOICE: &str = "app_script.invalid-writer-choice";
const REQUIRED: &str = "app_script.missing-required-field";
const MISSING: &str = "app_script.missing-delete-key";
const DELETE: &str = "app_script.invalid-delete-field";

pub(crate) struct AppScriptWriter(pub Option<Arc<ScriptWriter>>);

impl DeclaredAnalyzer for AppScriptWriter {
    const INSPECTION: InspectionSpec = InspectionSpec {
        id: "shopware.app_script.writer",
        description: "Checks payload structure, DAL field names, value types, enum and strict choice values, required create fields and delete keys in Twig app script writer payloads.",
        domain: "shopware.appScripts",
        scope: InspectionScope::Framework,
        languages: &[LanguageId::Twig],
        source: "shopware-lsp",
        codes: &[UNKNOWN, DELETE, PAYLOAD, VALUE, CHOICE, REQUIRED, MISSING],
    };
}

impl ProblemAnalyzer for AppScriptWriter {
    fn input_revision(&self, document: &TextDocument) -> Option<u64> {
        self.0
            .as_ref()
            .filter(|_| is_writer_script(document))
            .map_or(Some(0), |catalog| catalog.input_revision())
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        let Some(catalog) = self.0.as_ref().filter(|_| is_writer_script(document)) else {
            return Ok(Vec::new());
        };
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        let payloads = script_writer_payloads(&root, || ctx.is_cancelled());
        ctx.check()?;
        if payloads.rows.is_empty() && payloads.invalid.is_empty() {
            return Ok(Vec::new());
        }
        let targets = payloads
            .rows
            .iter()
            .map(|row| &row.target)
            .chain(payloads.invalid.iter().map(|input| &input.target));
        let Some(snapshot) = catalog.snapshot(ctx, document, targets) else {
            return Ok(Vec::new());
        };
        let mut problems = Vec::new();
        for input in payloads.invalid {
            ctx.check()?;
            if !has_errors(document, input.range) {
                problems.push(payload_problem(document, &snapshot, input));
            }
        }
        let mut choices = choice::Checks::new(&catalog.catalog.options);
        for row in payloads.rows {
            ctx.check()?;
            if !has_errors(document, row.hash.text_range()) {
                check_row(
                    ctx,
                    document,
                    &snapshot,
                    &mut choices,
                    row,
                    &payloads.literals,
                    &mut problems,
                )?;
            }
        }
        problems.sort_by_key(|p| p.range.start());
        problems.dedup_by(|a, b| a.range == b.range && a.id == b.id && a.message == b.message);
        Ok(problems)
    }
}

fn has_errors(document: &TextDocument, range: TextRange) -> bool {
    document
        .parse_errors()
        .iter()
        .any(|error| range.contains(error.range.start()))
}

fn payload_problem(
    document: &TextDocument,
    snapshot: &WriterSnapshot,
    input: InvalidWriterInput,
) -> Problem {
    let range = input.range;
    let (expected, message) = match input.expected {
        WriterInput::List { .. } => (
            "list",
            "A writer payload must be a list of rows. Pass one row as [{...}].",
        ),
        WriterInput::Row => (
            "row",
            "Each writer row must be a non-empty map of field names to values.",
        ),
    };
    let mut problem = warning(PAYLOAD, range, message.into());
    problem.payload = Some(json!({"entity":input.target.entity, "expected":expected}));
    // A keyed batch is also a map. Offer to wrap it only when the keys
    // describe one writable row, and never guess a missing delete key.
    if let WriterInput::List { single: Some(hash) } = input.expected
        && !has_errors(document, hash.text_range())
        && let Some(definition) = snapshot.owner(&input.target)
        && let Some(properties) = literal_properties(&hash)
        && properties.keys().all(|name| {
            definition
                .fields
                .iter()
                .any(|field| field.name == *name && writable(field, input.target.delete))
        })
        && (!input.target.delete
            || definition
                .required_delete_keys()
                .all(|key| properties.contains_key(key)))
        && let Some(text) = document
            .source()
            .get(usize::from(range.start())..usize::from(range.end()))
    {
        problem.fixes.push(swlsp_ide::inspections::rewrite_node_fix(
            "Wrap writer row in a list",
            text,
            format!("[{text}]"),
            false,
        ));
    }
    problem
}

fn check_row<'a>(
    ctx: &Context,
    document: &TextDocument,
    snapshot: &'a WriterSnapshot,
    choices: &mut choice::Checks<'a>,
    row: WriterRow,
    literals: &LiteralResolver,
    problems: &mut Vec<Problem>,
) -> Result<(), BoxError> {
    let Some(definition) = snapshot.owner(&row.target) else {
        return Ok(());
    };
    let Some(properties) = literal_properties(&row.hash) else {
        return Ok(());
    };
    let mut suggestions = Vec::new();
    for (name, property) in &properties {
        ctx.check()?;
        if property.is_shorthand() || name.contains('.') {
            continue;
        }
        let range = property.key_range;
        if let Some(field) = definition.fields.iter().find(|f| f.name == *name) {
            if row.target.delete && !field.primary {
                let mut problem = warning(
                    DELETE,
                    range,
                    format!(
                        "Deleting '{}' uses only primary keys. The field '{name}' is ignored.",
                        definition.name
                    ),
                );
                problem.payload = Some(json!({"entity":definition.name, "field":name}));
                problems.push(problem);
            } else if !row.target.delete
                && let Some(mut problem) = value::check(
                    ctx, document, definition, field, property, literals, choices,
                )
            {
                if problem.id.0 == CHOICE && !problem.fixes.is_empty() {
                    problem.element = Some(row.hash.clone().into());
                }
                problems.push(problem);
            }
            continue;
        }
        let Some(path) = FieldPath::in_source(document.source(), range) else {
            continue;
        };
        if let Some(PathCheck::Unknown(mut issue)) =
            check_path(&snapshot.php.definitions, definition, path, false, false)
        {
            issue.suggestion = issue.suggestion.filter(|s| {
                !properties.contains_key(s)
                    && definition
                        .fields
                        .iter()
                        .any(|f| f.name == *s && writable(f, row.target.delete))
            });
            // The typo fix already tells the user how to supply this key.
            if let Some(suggestion) = &issue.suggestion {
                suggestions.push(suggestion.clone());
            }
            problems.push(field_problem(UNKNOWN, issue));
        }
    }
    if let Some(problem) = required::check(
        snapshot,
        definition,
        &row,
        literals,
        &properties,
        &suggestions,
    ) {
        problems.push(problem);
    }
    Ok(())
}
