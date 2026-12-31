//! Field and structure diagnostics for Twig app script repository criteria.
use std::sync::Arc;

use serde_json::json;
use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionScope, InspectionSpec, Problem, TextDocument};

use super::util::warning;
use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer};
use crate::script_criteria::{Choice, ScriptCriteria, StructureIssue};

const UNKNOWN: &str = "app_script.unknown-field";
const DEPRECATED: &str = "app_script.deprecated-field";
const UNKNOWN_AGGREGATION: &str = "app_script.unknown-aggregation-result";
const MISSING: &str = "app_script.missing-criteria-property";
const AGGREGATION_TYPE: &str = "app_script.invalid-aggregation-type";
const AGGREGATION_VALUE: &str = "app_script.invalid-aggregation-value";
const FILTER_TYPE: &str = "app_script.invalid-filter-type";
const FILTER_CHOICE: &str = "app_script.invalid-filter-choice";
const FILTER_VALUE: &str = "app_script.invalid-filter-value";
const OPERATOR: &str = "app_script.invalid-filter-operator";
const ORDER: &str = "app_script.invalid-sort-direction";

pub(crate) struct AppScriptCriteria(pub Option<Arc<ScriptCriteria>>);

impl DeclaredAnalyzer for AppScriptCriteria {
    const INSPECTION: InspectionSpec = InspectionSpec {
        id: "shopware.app_script.criteria",
        description: "Checks DAL fields, deprecated fields, required properties, filters, aggregations, sorting and aggregation result names in Twig app scripts.",
        domain: "shopware.appScripts",
        scope: InspectionScope::Framework,
        languages: &[LanguageId::Twig],
        source: "shopware-lsp",
        codes: &[
            UNKNOWN,
            DEPRECATED,
            UNKNOWN_AGGREGATION,
            MISSING,
            AGGREGATION_TYPE,
            AGGREGATION_VALUE,
            FILTER_TYPE,
            FILTER_VALUE,
            FILTER_CHOICE,
            OPERATOR,
            ORDER,
        ],
    };
}

impl AppScriptCriteria {
    fn script(&self, document: &TextDocument) -> Option<(&ScriptCriteria, String)> {
        if !document.uri.contains("scripts") {
            return None;
        }
        let scripts = self.0.as_deref()?;
        let path = swlsp_uriutil::path(&document.uri).ok()?;
        swlsp_twig::is_script_path(&path).then_some((scripts, path))
    }
}

impl ProblemAnalyzer for AppScriptCriteria {
    fn input_revision(&self, document: &TextDocument) -> Option<u64> {
        self.script(document)
            .map_or(Some(0), |(scripts, _)| scripts.input_revision())
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        let Some((scripts, path)) = self.script(document) else {
            return Ok(Vec::new());
        };
        let issues = scripts.check(ctx, document, &path)?;
        let mut problems: Vec<_> = issues
            .fields
            .into_iter()
            .map(|field| super::dal_field::field_problem(UNKNOWN, field))
            .collect();
        // An app states no Shopware version: only the installed one counts.
        problems.extend(
            issues
                .deprecated
                .into_iter()
                .map(|field| super::dal_field::deprecated_problem(DEPRECATED, field, true)),
        );
        problems.extend(issues.choices.into_iter().map(|issue| {
            super::dal_field::choice_problem(
                document,
                FILTER_CHOICE,
                crate::inspections::CHANGE_FILTER_CHOICE,
                issue,
            )
        }));
        problems.extend(issues.structure.into_iter().map(structure_problem));
        problems.sort_by_key(|problem| problem.range.start());
        Ok(problems)
    }
}

fn structure_problem(issue: StructureIssue) -> Problem {
    match issue {
        StructureIssue::UnknownAggregation {
            name,
            range,
            suggestion,
        } => {
            let mut message = format!("Unknown aggregation result '{name}'.");
            if let Some(replacement) = &suggestion {
                message.push_str(&format!(" Did you mean '{replacement}'?"));
            }
            let mut problem = warning(UNKNOWN_AGGREGATION, range, message);
            problem.payload = Some(json!({
                "name": name,
                "suggestions": suggestion.as_slice(),
            }));
            problem
        }
        StructureIssue::Missing {
            subject,
            properties,
            range,
        } => {
            let message = format!("{subject} requires '{}'.", properties.join("' and '"));
            let mut problem = warning(MISSING, range, message);
            problem.payload = Some(json!({"subject":subject,"missing":properties}));
            problem
        }
        StructureIssue::EmptyRange(range) => {
            let mut problem = warning(
                MISSING,
                range,
                "A range filter needs at least one comparison in 'parameters'.".to_owned(),
            );
            problem.payload =
                Some(json!({"subject": "range", "requiredOneOf": Choice::RangeKey.values()}));
            problem
        }
        StructureIssue::InvalidAggregationProperty {
            property,
            expected,
            range,
        } => {
            let code = if property == "type" {
                AGGREGATION_TYPE
            } else {
                AGGREGATION_VALUE
            };
            let mut problem = warning(
                code,
                range,
                format!("Aggregation property '{property}' expects {expected}."),
            );
            problem.payload = Some(json!({"property": property, "expected": expected}));
            problem
        }
        StructureIssue::InvalidValue {
            filter,
            property,
            expected,
            actual,
            range,
        } => {
            let subject = if filter == "shorthand" {
                "A shorthand filter".to_owned()
            } else {
                format!("The '{filter}' filter")
            };
            let mut message =
                format!("{subject} expects {expected} for '{property}'. Found {actual}.");
            if filter == "equals" {
                message.push_str(" Use 'equalsAny' or 'equalsAll' for multiple values.");
            }
            let mut problem = warning(FILTER_VALUE, range, message);
            problem.payload = Some(json!({
                "filter": filter,
                "property": property,
                "expected": expected,
                "actual": actual,
            }));
            problem
        }
        StructureIssue::Invalid {
            choice,
            value,
            range,
            suggestion,
        } => {
            let (id, label) = match choice {
                Choice::AggregationType => (AGGREGATION_TYPE, "aggregation type"),
                Choice::HistogramInterval => (AGGREGATION_VALUE, "histogram interval"),
                Choice::FilterType => (FILTER_TYPE, "filter type"),
                Choice::SortOrder => (ORDER, "sort direction"),
                Choice::RangeKey => (OPERATOR, "range filter key"),
                Choice::RelativeOperator => (OPERATOR, "relative date operator"),
                Choice::NotOperator => (OPERATOR, "'not' filter operator"),
                Choice::MultiOperator => (OPERATOR, "'multi' filter operator"),
            };
            let mut message = format!("Unsupported {label} '{value}'.");
            if let Some(replacement) = suggestion {
                message.push_str(&format!(" Did you mean '{replacement}'?"));
            } else if choice != Choice::FilterType {
                message.push_str(&format!(" Expected one of {}.", choice.values().join(", ")));
            }
            let mut problem = warning(id, range, message);
            problem.payload = Some(json!({
                "kind": label,
                "value": value,
                "allowed": choice.values(),
                "suggestions": suggestion.as_slice(),
            }));
            problem
        }
    }
}
