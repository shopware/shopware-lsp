//! Adapter tests; group tests live next to their inspections.

use std::sync::Arc;

use crate::diagnostics::ProblemAnalyzer;
use serde_json::json;
use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionScope, InspectionSpec, Problem, TextDocument};
use swlsp_syntax::{TextRange, TextSize};

use crate::inspections::test_support::{check_diagnostics, check_fix};
use crate::inspections::{SUGGESTION_FIX_ID, new_analyzer_inspection};

const URI: &str = "file:///a.json";

struct Fixed(fn() -> Vec<Problem>);

impl ProblemAnalyzer for Fixed {
    fn analyze(&self, _: &Context, _: &Arc<TextDocument>) -> Result<Vec<Problem>, BoxError> {
        Ok((self.0)())
    }
}

const SPEC: InspectionSpec = InspectionSpec {
    id: "x",
    description: "Test inspection.",
    domain: "",
    scope: InspectionScope::Framework,
    languages: &[LanguageId::Json],
    source: "src",
    codes: &["x.code"],
};

fn range(start: u32, end: u32) -> TextRange {
    TextRange::new(TextSize::from(start), TextSize::from(end))
}

#[test]
fn analyzer_inspection_binds_distinct_suggestions_and_replaces_range() {
    std::hint::black_box(swlsp_parser_json::parse as fn(&str) -> _);
    let inspection = new_analyzer_inspection(
        SPEC,
        vec![Arc::new(Fixed(|| {
            vec![Problem {
                id: "x.code".into(),
                range: range(9, 14),
                payload: Some(json!({"suggestions": ["value", " value ", "", 3, "other"]})),
                ..Problem::default()
            }]
        }))],
    );
    let fixture = "{\"key\": \"{|x.code:valeu|}\"}";
    let (_, problems) = check_diagnostics(inspection.as_ref(), URI, fixture);
    assert_eq!(problems[0].fixes.len(), 2);
    let presentation = check_fix(
        inspection.as_ref(),
        URI,
        fixture,
        SUGGESTION_FIX_ID,
        "{\"key\": \"value\"}",
    );
    assert_eq!(presentation.title, "Replace with 'value'");
}

#[test]
fn analyzer_inspection_rejects_undeclared_codes_and_normalizes_payloads() {
    let inspection = new_analyzer_inspection(
        SPEC,
        vec![Arc::new(Fixed(|| {
            vec![Problem {
                id: "x.code".into(),
                payload: Some(json!("scalar")),
                ..Problem::default()
            }]
        }))],
    );
    let (doc, problems) = check_diagnostics(inspection.as_ref(), URI, "{|x.code:|}{}");
    assert_eq!(problems[0].payload, Some(json!({"payload": "scalar"})));

    let rejecting = new_analyzer_inspection(
        SPEC,
        vec![Arc::new(Fixed(|| {
            vec![Problem {
                id: "x.other".into(),
                ..Problem::default()
            }]
        }))],
    );
    let mut collector = crate::inspections::test_support::ProblemCollector::default();
    let error = rejecting
        .inspect(&Context::background(), &doc, &mut collector)
        .unwrap_err();
    assert!(error.to_string().contains("undeclared problem"));
}

#[test]
fn analyzer_adapters_remove_the_anchored_node_without_a_custom_fix() {
    use crate::inspections::BoundInspection;
    use swlsp_lsp::{FixResolution, Inspection, REMOVE_ELEMENT_FIX_ID};

    struct RemoveObject;
    impl ProblemAnalyzer for RemoveObject {
        fn analyze(
            &self,
            _: &Context,
            document: &Arc<TextDocument>,
        ) -> Result<Vec<Problem>, BoxError> {
            let object = document
                .root()
                .unwrap()
                .descendants()
                .find(|node| node.text() == r#"{"key":1}"#)
                .unwrap();
            Ok(vec![
                Problem {
                    id: "x.code".into(),
                    range: range(3, 6),
                    ..Problem::default()
                }
                .with_removal(object, "Remove object"),
            ])
        }
    }

    let analyzers: Vec<Arc<dyn ProblemAnalyzer>> = vec![Arc::new(RemoveObject)];
    let inspections: [Arc<dyn Inspection>; 2] = [
        new_analyzer_inspection(SPEC, analyzers.clone()),
        Arc::new(BoundInspection {
            definition: SPEC.definition(),
            analyzers,
            fixes: vec![],
            bind: None,
        }),
    ];
    for inspection in inspections {
        let presentation = check_fix(
            inspection.as_ref(),
            URI,
            r#"[{"{|x.code:key|}":1}]"#,
            REMOVE_ELEMENT_FIX_ID,
            "[]",
        );
        assert_eq!(presentation.title, "Remove object");
        assert_eq!(presentation.resolution, FixResolution::Lazy);
        assert!(presentation.preferred);
    }
}

#[test]
fn edit_fix_applies_multi_range_edits_and_rejects_stale_source() {
    use crate::inspections::{EDIT_FIX_ID, EditPlan, ProblemEditExt};
    use swlsp_lsp::RuleSpec;

    const RULE: RuleSpec = RuleSpec::hint("x.multi", "Update both entries.").opt_in();

    struct MultiEdit;
    impl ProblemAnalyzer for MultiEdit {
        fn analyze(&self, _: &Context, _: &Arc<TextDocument>) -> Result<Vec<Problem>, BoxError> {
            Ok(vec![
                Problem::from_rule(&RULE, range(2, 5), "Update keys").with_edit_plan(
                    EditPlan::new("Rename both keys")
                        .replace(range(2, 5), "foo", "bar")
                        .replace(range(10, 13), "baz", "qux"),
                ),
            ])
        }
    }
    impl crate::diagnostics::DeclaredAnalyzer for MultiEdit {
        const INSPECTION: InspectionSpec = InspectionSpec::new(
            "x.multi",
            "Multi-edit test.",
            "",
            &[LanguageId::Json],
            "src",
        );
        const RULES: &'static [RuleSpec] = &[RULE];
    }

    let inspection = crate::inspections::analyzer_inspection(MultiEdit);
    let definition = inspection.definition();
    assert_eq!(definition.problems.len(), 1);
    assert!(definition.problems[0].disabled_by_default);
    assert_eq!(
        definition.problems[0].help.unwrap().fix,
        "Update both entries."
    );

    let before = r#"{"{|x.multi:foo|}":1,"baz":2}"#;
    let presentation = crate::inspections::test_support::check_only_fix(
        inspection.as_ref(),
        URI,
        before,
        r#"{"bar":1,"qux":2}"#,
    );
    assert_eq!(presentation.title, "Rename both keys");
    assert!(presentation.preferred);

    // Mismatched expected text fails as stale.
    let (doc, problems) = check_diagnostics(inspection.as_ref(), URI, before);
    let mut bad_fix = problems[0].fixes[0].clone();
    bad_fix.payload = Some(json!({
        "title": "Rename both keys",
        "edits": [{"start": 2, "end": 5, "expected": "wrong", "replacement": "bar"}],
    }));
    let ctx = crate::inspections::test_support::fix_context(&doc, &problems[0], &bad_fix, None);
    let fix = crate::inspections::test_support::quick_fix_with_id(inspection.as_ref(), EDIT_FIX_ID);
    let error = fix
        .as_rewrite()
        .unwrap()
        .build(&Context::background(), &ctx)
        .unwrap_err();
    assert!(swlsp_lsp::is_stale_error(error.as_ref()));
}

#[test]
fn revalidated_edit_fix_rejects_when_external_state_changes() {
    use std::sync::atomic::{AtomicBool, Ordering};

    use crate::inspections::{EditPlan, ProblemEditExt, REVALIDATED_EDIT_FIX_ID};
    use swlsp_lsp::FixResolution;

    struct Stateful(Arc<AtomicBool>);
    impl ProblemAnalyzer for Stateful {
        fn analyze(&self, _: &Context, _: &Arc<TextDocument>) -> Result<Vec<Problem>, BoxError> {
            if !self.0.load(Ordering::SeqCst) {
                return Ok(Vec::new());
            }
            Ok(vec![
                Problem::new("x.code", range(9, 12), "Bad value").with_edit_plan(
                    EditPlan::new("Use ok")
                        .replace(range(9, 12), "bad", "ok")
                        .not_preferred()
                        .revalidate(),
                ),
            ])
        }
    }

    let valid = Arc::new(AtomicBool::new(true));
    let inspection = new_analyzer_inspection(SPEC, vec![Arc::new(Stateful(valid.clone()))]);
    let fixture = r#"{"key": "{|x.code:bad|}"}"#;
    let presentation = check_fix(
        inspection.as_ref(),
        URI,
        fixture,
        REVALIDATED_EDIT_FIX_ID,
        r#"{"key": "ok"}"#,
    );
    assert_eq!(presentation.resolution, FixResolution::Lazy);
    assert!(!presentation.preferred);

    let (doc, problems) = check_diagnostics(inspection.as_ref(), URI, fixture);
    valid.store(false, Ordering::SeqCst);
    let ctx = crate::inspections::test_support::fix_context(
        &doc,
        &problems[0],
        &problems[0].fixes[0],
        None,
    );
    let fix = crate::inspections::test_support::quick_fix_with_id(
        inspection.as_ref(),
        REVALIDATED_EDIT_FIX_ID,
    );
    let error = fix
        .as_rewrite()
        .unwrap()
        .build(&Context::background(), &ctx)
        .unwrap_err();
    assert!(swlsp_lsp::is_stale_error(error.as_ref()));
}

#[test]
fn simple_rewrite_fix_wraps_typed_payload() {
    use crate::inspections::{BoundInspection, SimpleRewriteFix, simple_fix};
    use serde::{Deserialize, Serialize};
    use swlsp_lsp::{FixContext, FixPresentation, bind_fix};
    use swlsp_rewrite::{Builder, WorkspacePlan};

    #[derive(Default, Serialize, Deserialize)]
    struct Payload {
        to: String,
    }

    struct ReplaceFix;
    impl SimpleRewriteFix for ReplaceFix {
        type Payload = Payload;
        fn id(&self) -> &'static str {
            "test-simple"
        }
        fn present(
            &self,
            _: &Context,
            _: &FixContext,
            payload: &Payload,
        ) -> Result<Option<FixPresentation>, BoxError> {
            Ok(Some(FixPresentation::quick_fix(format!(
                "Use {}",
                payload.to
            ))))
        }
        fn build(
            &self,
            _: &Context,
            fix: &FixContext,
            payload: Payload,
        ) -> Result<WorkspacePlan, BoxError> {
            fix.resolve_anchor()?;
            let mut builder = Builder::new(fix.source());
            builder.replace_range(fix.diagnostic_range()?, payload.to)?;
            fix.finish_builder(&builder)
        }
    }

    let inspection = BoundInspection {
        definition: SPEC.definition(),
        analyzers: vec![Arc::new(Fixed(|| {
            vec![
                Problem::new("x.code", range(9, 12), "Bad")
                    .with_fix(bind_fix("test-simple", Payload { to: "good".into() })),
            ]
        }))],
        fixes: vec![simple_fix(ReplaceFix)],
        bind: None,
    };
    let presentation = check_fix(
        &inspection,
        URI,
        r#"{"key": "{|x.code:bad|}"}"#,
        "test-simple",
        r#"{"key": "good"}"#,
    );
    assert_eq!(presentation.title, "Use good");
}

#[test]
fn edit_plan_from_edits_wraps_compiled_builder_edits() {
    use crate::inspections::test_support::check_only_fix;
    use crate::inspections::{EditPlan, ProblemEditExt};
    use swlsp_rewrite::Builder;

    struct FromEdits;
    impl ProblemAnalyzer for FromEdits {
        fn analyze(
            &self,
            _: &Context,
            document: &Arc<TextDocument>,
        ) -> Result<Vec<Problem>, BoxError> {
            let source = document.source();
            let mut builder = Builder::new(source);
            builder.replace_range(range(2, 5), "bar")?;
            builder.insert(13, ", \"ok\": true")?;
            let edits = builder.finish()?;
            Ok(vec![
                Problem::new("x.code", range(2, 5), "Rename key")
                    .with_edit_plan(EditPlan::from_edits("Rewrite JSON", source, &edits)),
            ])
        }
    }

    let inspection = new_analyzer_inspection(SPEC, vec![Arc::new(FromEdits)]);
    check_only_fix(
        inspection.as_ref(),
        URI,
        r#"{"{|x.code:foo|}": "val"}"#,
        r#"{"bar": "val", "ok": true}"#,
    );
}

#[test]
#[should_panic(expected = "rewrite introduced")]
fn check_only_fix_rejects_rewrite_introducing_parse_errors() {
    use crate::inspections::test_support::check_only_fix;
    use crate::inspections::{EditPlan, ProblemEditExt};

    std::hint::black_box(swlsp_parser_json::parse as fn(&str) -> _);

    struct BrokenFix;
    impl ProblemAnalyzer for BrokenFix {
        fn analyze(&self, _: &Context, _: &Arc<TextDocument>) -> Result<Vec<Problem>, BoxError> {
            Ok(vec![
                Problem::new("x.code", range(2, 5), "Break JSON").with_edit_plan(
                    EditPlan::new("Break JSON").replace(range(2, 5), "foo", "foo\"\"broken"),
                ),
            ])
        }
    }

    let inspection = new_analyzer_inspection(SPEC, vec![Arc::new(BrokenFix)]);
    check_only_fix(
        inspection.as_ref(),
        URI,
        r#"{"{|x.code:foo|}": "val"}"#,
        r#"{"foo""broken": "val"}"#,
    );
}

#[test]
fn check_fix_all_applies_preferred_fixes_sequentially_and_skips_non_preferred() {
    use crate::inspections::test_support::check_fix_all;
    use crate::inspections::{EditPlan, ProblemEditExt};

    std::hint::black_box(swlsp_parser_json::parse as fn(&str) -> _);

    struct MultiFix;
    impl ProblemAnalyzer for MultiFix {
        fn analyze(
            &self,
            _: &Context,
            document: &Arc<TextDocument>,
        ) -> Result<Vec<Problem>, BoxError> {
            let source = document.source();
            let mut problems = Vec::new();
            for (index, _) in source.match_indices("bad") {
                let r = range(index as u32, (index + 3) as u32);
                problems.push(
                    Problem::new("x.code", r, "Replace bad")
                        .with_edit_plan(EditPlan::new("Use ok").replace(r, "bad", "ok")),
                );
            }
            if let Some(index) = source.find("manual") {
                let r = range(index as u32, (index + 6) as u32);
                problems.push(
                    Problem::new("x.code", r, "Manual change").with_edit_plan(
                        EditPlan::new("Use auto")
                            .replace(r, "manual", "auto")
                            .not_preferred(),
                    ),
                );
            }
            Ok(problems)
        }
    }

    let inspection = new_analyzer_inspection(SPEC, vec![Arc::new(MultiFix)]);
    let applied = check_fix_all(
        inspection.as_ref(),
        URI,
        r#"{"a": "bad", "b": "manual", "c": "bad"}"#,
        r#"{"a": "ok", "b": "manual", "c": "ok"}"#,
    );
    assert_eq!(applied, 2);
}
