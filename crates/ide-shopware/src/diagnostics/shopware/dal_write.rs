//! Rows PHP code writes through a repository: required fields missing from
//! a created entity, and the name and value of each field.
mod fields;

use std::sync::Arc;

use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionSpec, Problem, RuleSpec, TextDocument, bind_fix};
use swlsp_parser_php::syntax::PHP_MEMBER_CALL;

use super::util::{has_errors, missing_fields};
use crate::dal_criteria::php::name_context;
use crate::dal_write::{PhpWriter, Write, has_write_calls};
use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer};
use crate::inspections::ADD_ENTITY_FIELDS;
use fields::{DEPRECATED, UNKNOWN, VALUE, check_row};

const REQUIRED: RuleSpec = RuleSpec::warning(
    "shopware.dal.missing-required-field",
    "Supply the listed fields in the row: Shopware rejects the write without them. An owning association can supply its foreign key. In VS Code, a quick fix inserts the fields and tabs through the values.",
)
.exceptions("Checks rows written as array literals directly in EntityRepository::create(), and in upsert() when the row has no ID or a literal null. The entity must be known from the repository's collection type, its service binding or a container get('<entity>.repository'). Honors defaults and inherited values. Skips rows held in variables, rows with spread or computed keys, nested rows and fields a definition adds behind a condition.")
.opt_out("Suppress the warning if an extension supplies the value while writing.");

pub(crate) struct DalWriteAnalyzer(pub Option<PhpWriter>);

impl DeclaredAnalyzer for DalWriteAnalyzer {
    const INSPECTION: InspectionSpec = InspectionSpec::new(
        "shopware.dal.write",
        "Checks the field names, value types and required fields of entities written through a PHP repository.",
        "shopware.dal",
        &[LanguageId::Php],
        "shopware-lsp",
    );
    const RULES: &'static [RuleSpec] = &[REQUIRED, UNKNOWN, VALUE, DEPRECATED];
}

impl ProblemAnalyzer for DalWriteAnalyzer {
    fn input_revision(&self, document: &TextDocument) -> Option<u64> {
        self.0
            .as_ref()
            .filter(|_| has_write_calls(document.source()))
            .map_or(Some(0), PhpWriter::input_revision)
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        let Some(writer) = self
            .0
            .as_ref()
            .filter(|_| has_write_calls(document.source()))
        else {
            return Ok(Vec::new());
        };
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        // Most calls of these names are not repository writes. Load the
        // names and the definitions only for one with literal rows.
        let mut inputs = None;
        let scope = fields::Scope::new(writer, document)?;
        let mut problems = Vec::new();
        for call in root
            .descendants()
            .filter(|node| node.kind() == PHP_MEMBER_CALL)
        {
            ctx.check()?;
            let Some(write) = Write::at(&call) else {
                continue;
            };
            if inputs.is_none() {
                let Some(snapshot) = writer.snapshot(ctx) else {
                    break;
                };
                inputs = Some((snapshot, name_context(&root)));
            }
            let Some((snapshot, names)) = &inputs else {
                break;
            };
            let definitions = &snapshot.definitions;
            let Some(definition) = writer.owner(ctx, document, names, &write, definitions) else {
                continue;
            };
            for array in &write.rows {
                if has_errors(document, array.text_range()) {
                    continue;
                }
                let corrections =
                    check_row(ctx, &scope, definitions, definition, array, &mut problems)?;
                let Some(row) = write.creation(array) else {
                    continue;
                };
                let missing = row.missing(&corrections, definition, definitions);
                if let Some(mut problem) =
                    missing_fields(REQUIRED.code, &row.array, definition, &missing)
                {
                    problem.fixes.push(bind_fix(ADD_ENTITY_FIELDS, corrections));
                    problems.push(problem);
                }
            }
        }
        ctx.check()?;
        Ok(problems)
    }
}
