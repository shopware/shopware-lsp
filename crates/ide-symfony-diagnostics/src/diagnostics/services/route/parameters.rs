//! Only check complete, statically keyed maps. Extra parameters may be query
//! strings, so a typo requires a unique match to a *missing* placeholder.
mod arguments;

use super::problem;
use serde_json::json;
use swlsp_ide::inspections::rewrite_node_fix;
use swlsp_lsp::{Problem, TextDocument};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_symfony::Route;
use swlsp_syntax::{SyntaxNode, TextRange};

struct Key {
    name: String,
    range: TextRange,
    shorthand: bool,
}

pub(super) fn check(
    document: &TextDocument,
    literal: &SyntaxNode,
    route: &Route,
    result: &mut Vec<Problem>,
) {
    if !route.path.contains('{') || route.defaults.dynamic {
        return;
    }
    let Some(args) = arguments::extract(literal) else {
        return;
    };
    let missing: Vec<_> = route
        .required_parameters()
        .into_iter()
        .filter(|name| !args.keys.iter().any(|key| key.name == *name))
        .collect();
    if missing.is_empty() {
        return;
    }
    let known = route.parameters();
    let mut absent = Vec::new();
    for name in &missing {
        let mut candidates = args
            .keys
            .iter()
            .filter(|key| !known.contains(&key.name) && close(&key.name, name));
        if let Some(key) = candidates.next()
            && candidates.next().is_none()
            && !missing
                .iter()
                .any(|other| other != name && close(&key.name, other))
        {
            let mut finding = problem(
                "symfony.route.parameter-typo",
                key.range,
                format!(
                    "Route '{}' requires '{name}'. Did you mean '{name}' instead of '{}'?",
                    route.name, key.name
                ),
                DiagnosticSeverity::WARNING,
            );
            finding.payload =
                Some(json!({"routeName": route.name, "parameter": name, "key": key.name}));
            // Renaming a shorthand key must keep the original variable read.
            let replacement = if key.shorthand {
                format!("{name}: {}", key.name)
            } else {
                name.clone()
            };
            finding.fixes.push(rewrite_node_fix(
                format!("Rename route parameter '{}' to '{name}'", key.name),
                &key.name,
                replacement,
                false,
            ));
            result.push(finding);
        } else {
            absent.push(name.as_str());
        }
    }
    if absent.is_empty() {
        return;
    }
    let names = absent.join("', '");
    let plural = if absent.len() == 1 {
        "parameter"
    } else {
        "parameters"
    };
    let mut finding = problem(
        "symfony.route.parameter-missing",
        args.range,
        format!(
            "Missing required {plural} '{names}' for route '{}'",
            route.name
        ),
        DiagnosticSeverity::ERROR,
    );
    finding.payload = Some(json!({"routeName":route.name, "parameters":absent}));
    if let Some(expected) = document
        .source()
        .get(usize::from(args.range.start())..usize::from(args.range.end()))
        && let Some(replacement) = args.insert(expected, &absent)
    {
        finding.fixes.push(rewrite_node_fix(
            format!("Add route {plural} '{names}'"),
            expected,
            replacement,
            false,
        ));
    }
    result.push(finding);
}

fn close(key: &str, name: &str) -> bool {
    key.eq_ignore_ascii_case(name)
        || (name.len() >= 4
            && key.len().abs_diff(name.len()) <= 1
            && key.is_ascii()
            && strsim::osa_distance(key, name) == 1)
}
