//! Missing inputs for deletes and definite creates. Never invent values
//! for required fields or change a partial update into a create.
use super::{MISSING, REQUIRED, WriterSnapshot, warning};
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
    let code = if row.target.delete { MISSING } else { REQUIRED };
    let (last, first) = missing.split_last()?;
    let names = if first.is_empty() {
        last.to_string()
    } else {
        format!("{}' and '{last}", first.join("', '"))
    };
    let message = if row.target.delete {
        format!(
            "Missing primary {} '{names}' in delete row for '{}'.",
            if missing.len() == 1 { "key" } else { "keys" },
            definition.name
        )
    } else {
        format!(
            "Missing required {} '{names}' when creating '{}'.",
            if missing.len() == 1 {
                "field"
            } else {
                "fields"
            },
            definition.name
        )
    };
    let mut problem = warning(code, row.hash.range_trimmed_trivia(), message);
    if !row.target.delete
        && missing
            .iter()
            .all(|name| swlsp_twig::is_twig_identifier(name))
    {
        problem.element = Some(row.hash.clone().into());
        problem
            .fixes
            .push(bind_fix(ADD_REQUIRED_FIELDS, suggestions));
    }
    problem.payload = Some(json!({"entity":definition.name, "missing":missing}));
    Some(problem)
}
