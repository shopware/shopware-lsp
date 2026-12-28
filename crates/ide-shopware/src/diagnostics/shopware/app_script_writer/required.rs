//! Missing inputs for deletes and definite creates. Never invent values
//! for required fields or change a partial update into a create.
use super::{MISSING, REQUIRED, WriterSnapshot, warning};
use crate::diagnostics::shopware::util::{missing_fields, quoted_names};
use crate::inspections::ADD_REQUIRED_FIELDS;
use serde_json::json;
use std::collections::BTreeMap;
use swlsp_lsp::{Problem, bind_fix};
use swlsp_shopware_dal::Definition;
use swlsp_syntax::SyntaxNodeExt;
use swlsp_twig::{LiteralProperty, LiteralResolver, WriterRow};

pub(super) fn check(
    snapshot: &WriterSnapshot,
    definition: &Definition,
    row: &WriterRow,
    literals: &LiteralResolver,
    properties: &BTreeMap<String, LiteralProperty>,
    suggestions: &[String],
) -> Option<Problem> {
    // The payload diagnostic already covers an empty row.
    if properties.is_empty() {
        return None;
    }
    let missing =
        snapshot.missing_inputs(definition, &row.target, literals, properties, suggestions);
    if row.target.delete {
        let (last, first) = missing.split_last()?;
        let mut problem = warning(
            MISSING,
            row.hash.range_trimmed_trivia(),
            format!(
                "Missing primary {} {} in delete row for '{}'.",
                if first.is_empty() { "key" } else { "keys" },
                quoted_names(first, last),
                definition.name
            ),
        );
        problem.payload = Some(json!({"entity":definition.name, "missing":missing}));
        return Some(problem);
    }
    let mut problem = missing_fields(REQUIRED, &row.hash, definition, &missing)?;
    if missing
        .iter()
        .all(|name| swlsp_twig::is_twig_identifier(name))
    {
        problem
            .fixes
            .push(bind_fix(ADD_REQUIRED_FIELDS, suggestions));
    }
    Some(problem)
}
