//! Validate only closed, unambiguous top-level writer.sync operations.
use serde_json::json;
use swlsp_lsp::{DiagnosticId, Problem, TextDocument};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};
use swlsp_twig::{LiteralValue, literal_properties};

use super::{EntityAccess, EntityUse, closest};

const CODE: &str = "app_script.invalid-sync-operation";

pub(super) fn check(
    document: &TextDocument,
    hash: &SyntaxNode,
    problems: &mut Vec<Problem>,
) -> Option<EntityUse> {
    if document
        .parse_errors()
        .iter()
        .any(|error| hash.text_range().contains(error.range.start()))
    {
        return None;
    }
    let properties = literal_properties(hash)?;
    let missing: Vec<_> = ["entity", "action", "payload"]
        .into_iter()
        .filter(|key| !properties.contains_key(*key))
        .collect();
    if !missing.is_empty() {
        let mut issue = invalid(
            hash.range_trimmed_trivia(),
            format!(
                "Writer sync operation requires '{}'.",
                missing.join("' and '")
            ),
        );
        issue.payload = Some(json!({"missing":missing}));
        problems.push(issue);
        return None;
    }

    let action = properties.get("action")?;
    let mut access = EntityAccess::Other;
    if let Some((value, range)) = action.string() {
        access = EntityAccess::writer(Some(&value));
        if access == EntityAccess::Other {
            let mut problem = invalid(
                range,
                format!("Unknown sync action '{value}'. Use 'upsert' or 'delete'."),
            );
            let suggestion = closest(&value, ["upsert", "delete"].into_iter());
            problem.payload = Some(json!({"action":value,"suggestions":suggestion.as_slice()}));
            if let Some(replacement) = suggestion {
                problem.fixes.push(swlsp_ide::inspections::rewrite_node_fix(
                    format!("Replace with '{replacement}'"),
                    value,
                    replacement,
                    false,
                ));
            }
            problems.push(problem);
        }
    } else if let Some((_, range)) = action.literal() {
        problems.push(invalid(
            range,
            "Sync action must be 'upsert' or 'delete'.".into(),
        ));
    }
    if let Some((value, range)) = properties.get("payload")?.literal() {
        match value {
            LiteralValue::Array { empty: false } | LiteralValue::Hash { empty: false } => {}
            _ => {
                access = EntityAccess::Other;
                problems.push(invalid(
                    range,
                    "Sync payload must be a non-empty collection.".into(),
                ));
            }
        }
    }

    let target = properties.get("entity")?;
    if let Some((entity, range)) = target.string()
        && !entity.is_empty()
    {
        if entity.contains('\\') {
            return None;
        }
        return Some(EntityUse {
            entity,
            range,
            access,
            criteria: None,
        });
    }
    if let Some((_, range)) = target.literal() {
        problems.push(invalid(
            range,
            "Sync entity must be a non-empty entity name.".into(),
        ));
    }
    None
}

fn invalid(range: TextRange, message: String) -> Problem {
    Problem {
        id: DiagnosticId::from(CODE),
        range,
        message,
        severity: Some(DiagnosticSeverity::ERROR),
        source: "shopware-lsp".to_owned(),
        payload: Some(json!({"operation":"sync"})),
        ..Problem::default()
    }
}
