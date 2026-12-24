//! Diagnostics for literal DAL paths in PHP and Administration Criteria.
use serde_json::json;
use std::sync::Arc;
use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionScope, InspectionSpec, Problem, TextDocument};
use swlsp_parser_js::syntax::JS_STRING;
use swlsp_parser_php::syntax::PHP_STRING;
use swlsp_shopware_dal as dal;

use super::util::warning;
use crate::dal_criteria::{
    CriteriaEntities,
    check::{PathCheck, UnknownField, check_criteria_path},
    filter::Values,
    php,
};
use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer};

use crate::dal_criteria::choices::{Checks, ChoiceIssue};
use crate::inspections::{CHANGE_FILTER_CHOICE, ChoiceCorrection};

const FILTER_CHOICE: &str = "shopware.dal.invalid-filter-choice";

pub(super) fn choice_problem(
    document: &TextDocument,
    code: &str,
    fix_id: &str,
    issue: ChoiceIssue,
) -> Problem {
    let mut expected = issue.expected.join(", ");
    if issue.truncated {
        expected.push_str(", …");
    }
    let mut problem = warning(
        code,
        issue.range,
        format!(
            "Field '{}.{}' expects one of {expected}.",
            issue.entity, issue.field
        ),
    );
    problem.payload =
        Some(json!({"entity":issue.entity,"field":issue.field,"expected":issue.expected}));
    if let Some(replacement) = &issue.replacement
        && let Some(raw) = document
            .source()
            .get(usize::from(issue.range.start())..usize::from(issue.range.end()))
        && let Some(correction) = ChoiceCorrection::new(&issue.field, raw, replacement)
    {
        problem.fixes.push(swlsp_lsp::bind_fix(fix_id, correction));
    }
    problem
}

const UNKNOWN: &str = "shopware.dal.unknown-field";

pub(super) fn field_problem(code: &str, field: UnknownField) -> Problem {
    let kind = if field.association {
        "association"
    } else {
        "field"
    };
    let mut message = format!(
        "Unknown DAL {kind} '{}' on entity '{}'.",
        field.name, field.entity
    );
    if let Some(replacement) = &field.suggestion {
        message.push_str(&format!(" Did you mean '{replacement}'?"));
    }
    let mut problem = warning(code, field.range, message);
    problem.payload = Some(json!({
        "entity": field.entity,
        "field": field.name,
        "association": field.association,
        "suggestions": field.suggestion.as_slice(),
    }));
    problem
}

pub(crate) struct DalFieldAnalyzer(pub CriteriaEntities);

impl DeclaredAnalyzer for DalFieldAnalyzer {
    const INSPECTION: InspectionSpec = InspectionSpec {
        id: "shopware.dal.field",
        description: "Checks literal DAL paths and equality filter choices in PHP filters, PHP Criteria and Administration Criteria.",
        domain: "shopware.dal",
        scope: InspectionScope::Framework,
        languages: &[LanguageId::Php, LanguageId::JavaScript, LanguageId::Vue],
        source: "shopware-lsp",
        codes: &[UNKNOWN, FILTER_CHOICE],
    };
}

fn candidate(document: &TextDocument) -> bool {
    let source = document.source();
    match document.language {
        Some(LanguageId::Php) => {
            php::has_criteria_calls(source) || (source.contains("Filter") && source.contains('.'))
        }
        Some(LanguageId::JavaScript | LanguageId::Vue) => source.contains("repositoryFactory"),
        _ => false,
    }
}

impl ProblemAnalyzer for DalFieldAnalyzer {
    fn input_revision(&self, document: &TextDocument) -> Option<u64> {
        if !candidate(document) {
            return Some(0);
        }
        let mut revision = self.0.catalog.input_revision()?;
        if document.language == Some(LanguageId::Php) || document.source().contains("equals") {
            revision = revision.wrapping_add(self.0.catalog.options.input_revision());
        }
        if document.language == Some(LanguageId::Php)
            && let Some(resolver) = &self.0.repositories
        {
            return Some(revision.wrapping_add(resolver.input_revision()?));
        }
        Some(revision)
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        if !candidate(document) {
            return Ok(Vec::new());
        }
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        let source = document.source();
        let php = document.language == Some(LanguageId::Php);
        let kind = if php { PHP_STRING } else { JS_STRING };
        // Only load the shared catalog when a literal needs resolution.
        let snapshot = std::cell::OnceCell::new();
        let definitions = || {
            snapshot
                .get_or_init(|| self.0.catalog.snapshot(ctx))
                .as_ref()
                .map(|snapshot| snapshot.definitions.as_slice())
        };
        let mut php_scopes =
            php.then(|| php::Scopes::new(&root, document, self.0.repositories.as_deref()));
        let mut js_scopes = None;
        let mut choices = Checks::new(&self.0.catalog.options);
        let mut problems = Vec::new();
        for literal in root.descendants().filter(|node| node.kind() == kind) {
            ctx.check()?;
            let mut filter_kind = None;
            let issue = if let Some(scopes) = php_scopes.as_mut() {
                let Some((path, reference)) = dal::php_field_reference(source, &literal) else {
                    continue;
                };
                if !path.is_closed_literal(source) {
                    continue;
                }
                if let dal::PhpFieldReference::Filter(class) = &reference {
                    filter_kind = php::filter_kind(&scopes.names, class);
                    if filter_kind.is_none() {
                        continue;
                    }
                }
                let Some(definitions) = definitions() else {
                    break;
                };
                scopes.check(ctx, &literal, &reference, definitions, path)
            } else {
                let Some((path, kind)) = dal::js_field_path(source, &literal) else {
                    continue;
                };
                if !path.is_closed_literal(source) {
                    continue;
                }
                let scopes = js_scopes.get_or_insert_with(|| dal::JsCriteriaScopes::new(&root));
                let Some(root) = scopes.confirmed_root(&literal) else {
                    continue;
                };
                let Some(definitions) = definitions() else {
                    break;
                };
                check_criteria_path(
                    definitions,
                    &root,
                    path,
                    kind == dal::JsFieldReferenceKind::Association,
                )
            };
            match issue {
                Some(PathCheck::Unknown(field)) => problems.push(field_problem(UNKNOWN, field)),
                Some(PathCheck::Scalar(owner, field)) if field.write_options.is_some() => {
                    let values = if php {
                        filter_kind.and_then(|kind| Values::php(&literal, kind))
                    } else {
                        Values::js(&literal)
                    };
                    if let Some(values) = values
                        && let Some(filter) = choices.filter(ctx, owner, field)
                    {
                        values.check(ctx, document, &filter, |issue| {
                            problems.push(choice_problem(
                                document,
                                FILTER_CHOICE,
                                CHANGE_FILTER_CHOICE,
                                issue,
                            ))
                        });
                    }
                }
                _ => {}
            }
        }
        ctx.check()?;
        Ok(problems)
    }
}
