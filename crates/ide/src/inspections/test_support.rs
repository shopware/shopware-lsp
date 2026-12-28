//! Shared test helpers.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use swlsp_lsp::{
    BoundFix, BoxError, Context, DocumentResolver, DocumentSnapshot, FixContext, FixPresentation,
    Inspection, Problem, ProblemReporter, QuickFix, TextDocument, fixture, parse_path,
    protocol_range,
};
use swlsp_lsp_protocol as protocol;
use swlsp_rewrite::ElementHandle;
use swlsp_syntax::{SyntaxNodeExt, TextRange};

/// Collects reported problems unchanged.
#[derive(Default)]
pub struct ProblemCollector {
    pub problems: Vec<Problem>,
}

impl ProblemReporter for ProblemCollector {
    fn report(&mut self, problem: Problem) -> Result<(), BoxError> {
        self.problems.push(problem);
        Ok(())
    }
}

#[derive(Default, Clone)]
pub struct StaticDocumentResolver(pub HashMap<String, DocumentSnapshot>);

impl DocumentResolver for StaticDocumentResolver {
    fn resolve_document(&self, _ctx: &Context, uri: &str) -> Result<DocumentSnapshot, BoxError> {
        self.0
            .get(uri)
            .cloned()
            .ok_or_else(|| format!("document {uri} not found").into())
    }
}

pub fn document(uri: &str, source: &str) -> Arc<TextDocument> {
    Arc::new(TextDocument::new(uri, source, 1))
}

pub fn inspect(inspection: &dyn Inspection, document: &Arc<TextDocument>) -> Vec<Problem> {
    let mut collector = ProblemCollector::default();
    inspection
        .inspect(&Context::background(), document, &mut collector)
        .expect("inspect");
    collector.problems
}

pub fn quick_fix_with_id(inspection: &dyn Inspection, id: &str) -> Arc<dyn QuickFix> {
    let fix = inspection
        .quick_fixes()
        .into_iter()
        .find(|fix| fix.id().0 == id)
        .unwrap_or_else(|| panic!("quick fix {id:?} was not registered"));
    assert!(
        fix.as_rewrite().is_some(),
        "quick fix {id:?} is not a rewrite"
    );
    fix
}

pub fn fix_context(
    document: &Arc<TextDocument>,
    problem: &Problem,
    bound: &BoundFix,
    documents: Option<Arc<dyn DocumentResolver>>,
) -> FixContext {
    let element = problem
        .element
        .clone()
        .or_else(|| {
            document
                .root()
                .and_then(|root| root.descendant_for_range(problem.range))
        })
        .expect("problem element");
    let anchor = ElementHandle::new(
        document.uri.clone(),
        document.version,
        document.language.expect("language"),
        element,
    );
    FixContext {
        document: document.clone(),
        diagnostic: protocol::Diagnostic {
            range: wire_range(document, problem.range),
            code: Some(serde_json::Value::String(problem.id.0.clone())),
            message: problem.message.clone(),
            ..protocol::Diagnostic::default()
        },
        anchor,
        problem_payload: problem.payload.clone(),
        fix_payload: bound.payload.clone(),
        documents: documents.unwrap_or_else(|| Arc::new(StaticDocumentResolver::default())),
    }
}

pub fn wire_range(document: &TextDocument, range: TextRange) -> protocol::Range {
    protocol_range(document.line_index(), range)
}

/// Verifies `updated` does not introduce new parser errors compared to
/// `document`, mirroring `Server::validate_workspace_plan`.
pub fn assert_no_new_parse_errors(document: &TextDocument, updated: &str, label: &str) {
    if let Some((_, parse)) = parse_path(&document.uri, updated) {
        let before = document.parse_errors().len();
        let after = parse.errors.len();
        assert!(
            after <= before,
            "{label}: rewrite introduced {} parser error(s) (before {before}, after {after}): {:?}\n--- output ---\n{updated}",
            after - before,
            parse.errors
        );
    }
}

/// Builds the fix and applies its single document plan, asserting it
/// introduces no new parser errors.
pub fn apply_single(fix: &Arc<dyn QuickFix>, context: &FixContext) -> String {
    let plan = fix
        .as_rewrite()
        .expect("rewrite fix")
        .build(&Context::background(), context)
        .expect("build");
    assert_eq!(plan.documents.len(), 1, "plan documents");
    let updated = plan.documents[0].apply().expect("apply");
    assert_no_new_parse_errors(&context.document, &updated, fix.id().as_str());
    updated
}

/// Asserts that `inspection` reports exactly the problems marked in
/// `fixture` (see [`swlsp_lsp::fixture`]) for the document `uri`, and returns
/// them in markup order.
pub fn check_diagnostics(
    inspection: &dyn Inspection,
    uri: &str,
    fixture: &str,
) -> (Arc<TextDocument>, Vec<Problem>) {
    fixture::check(uri, fixture, |document| inspect(inspection, document))
}

/// Applies the quick fix `fix_id` to the one problem marked in `before`
/// that has it bound, and asserts the result is `after`. `before` may mark
/// other problems, and the inspection may report unmarked ones; both are
/// ignored, so the fixture of [`check_diagnostics`] can be reused. Returns
/// the fix's presentation.
pub fn check_fix(
    inspection: &dyn Inspection,
    uri: &str,
    before: &str,
    fix_id: &str,
    after: &str,
) -> FixPresentation {
    check_fix_with(inspection, uri, before, fix_id, after, None)
}

/// [`check_fix`] with other open documents for cross-file fixes.
pub fn check_fix_with(
    inspection: &dyn Inspection,
    uri: &str,
    before: &str,
    fix_id: &str,
    after: &str,
    documents: Option<Arc<dyn DocumentResolver>>,
) -> FixPresentation {
    let (source, marked) = fixture::parse(before);
    let document = document(uri, &source);
    let problems = inspect(inspection, &document);
    let candidates: Vec<(&Problem, &BoundFix)> = problems
        .iter()
        .filter(|problem| {
            marked
                .iter()
                .any(|mark| mark.code == problem.id.as_str() && mark.range == problem.range)
        })
        .filter_map(|problem| {
            let bound = problem
                .fixes
                .iter()
                .find(|bound| bound.id.as_str() == fix_id)?;
            Some((problem, bound))
        })
        .collect();
    let Some(&(problem, bound)) = candidates.first() else {
        let reported: Vec<_> = problems
            .iter()
            .map(|problem| fixture::Marked::new(problem.id.as_str(), problem.range))
            .collect();
        panic!(
            "expected one marked problem with fix {fix_id:?}, found 0; reported:\n{}",
            fixture::render(&source, &reported)
        );
    };
    let same_target = candidates.iter().all(|(other, other_bound)| {
        other.id == problem.id
            && other.range == problem.range
            && other_bound.id == bound.id
            && other_bound.payload == bound.payload
    });
    if !same_target {
        let reported: Vec<_> = problems
            .iter()
            .map(|problem| fixture::Marked::new(problem.id.as_str(), problem.range))
            .collect();
        panic!(
            "expected one marked problem with fix {fix_id:?}, found {}; reported:\n{}",
            candidates.len(),
            fixture::render(&source, &reported)
        );
    }
    let fix = quick_fix_with_id(inspection, fix_id);
    let context = fix_context(&document, problem, bound, documents);
    let presentation = fix
        .present(&Context::background(), &context)
        .expect("present")
        .unwrap_or_else(|| panic!("fix {fix_id:?} is not offered"));
    assert_eq!(apply_single(&fix, &context), after, "fix {fix_id:?}");
    presentation
}

/// Applies the sole quick fix bound to the one marked problem in `before` and
/// asserts the result is `after`. Useful when an inspection binds a single
/// built-in fix and repeating its fix ID adds noise.
pub fn check_only_fix(
    inspection: &dyn Inspection,
    uri: &str,
    before: &str,
    after: &str,
) -> FixPresentation {
    let (source, marked) = fixture::parse(before);
    let document = document(uri, &source);
    let problems = inspect(inspection, &document);
    let candidates: Vec<(&Problem, &BoundFix)> = problems
        .iter()
        .filter(|problem| {
            marked
                .iter()
                .any(|mark| mark.code == problem.id.as_str() && mark.range == problem.range)
        })
        .flat_map(|problem| problem.fixes.iter().map(move |bound| (problem, bound)))
        .collect();
    let [(problem, bound)] = candidates.as_slice() else {
        panic!(
            "expected exactly one bound fix on marked problem, found {}",
            candidates.len()
        );
    };
    let fix = quick_fix_with_id(inspection, bound.id.as_str());
    let context = fix_context(&document, problem, bound, None);
    let presentation = fix
        .present(&Context::background(), &context)
        .expect("present")
        .unwrap_or_else(|| panic!("fix {:?} is not offered", bound.id));
    assert_eq!(apply_single(&fix, &context), after, "fix {:?}", bound.id);
    presentation
}

/// Applies every unambiguous preferred single-document rewrite fix offered by
/// `inspection` sequentially in memory until none remain, asserting no new
/// parser errors and no fix cycles, and compares the final text with `after`.
/// Accepts either plain source or `{|code:text|}` fixture markup for `before`.
/// Returns the number of fixes applied.
pub fn check_fix_all(inspection: &dyn Inspection, uri: &str, before: &str, after: &str) -> usize {
    check_fix_all_with(inspection, uri, before, after, None)
}

/// [`check_fix_all`] with other open documents for cross-file lookups.
pub fn check_fix_all_with(
    inspection: &dyn Inspection,
    uri: &str,
    before: &str,
    after: &str,
    documents: Option<Arc<dyn DocumentResolver>>,
) -> usize {
    const MAX_STEPS: usize = 200;
    let (source, _) = fixture::parse(before);
    let mut current = document(uri, &source);
    let mut seen = HashSet::new();
    let mut applied = 0usize;
    let fixes: HashMap<String, Arc<dyn QuickFix>> = inspection
        .quick_fixes()
        .into_iter()
        .map(|fix| (fix.id().0, fix))
        .collect();
    let ctx = Context::background();
    loop {
        seen.insert(current.source().to_owned());
        let problems = inspect(inspection, &current);
        let mut stepped = false;
        for problem in &problems {
            let mut preferred: Vec<(Arc<dyn QuickFix>, FixContext)> = Vec::new();
            for bound in &problem.fixes {
                let Some(fix) = fixes.get(bound.id.as_str()) else {
                    continue;
                };
                if fix.as_rewrite().is_none() {
                    continue;
                }
                let context = fix_context(&current, problem, bound, documents.clone());
                let Some(presentation) = fix.present(&ctx, &context).expect("present") else {
                    continue;
                };
                if presentation.preferred
                    && presentation.kind.as_ref() == Some(&protocol::CodeActionKind::QUICKFIX)
                {
                    preferred.push((fix.clone(), context));
                }
            }
            if preferred.len() != 1 {
                continue;
            }
            let (fix, context) = preferred.pop().unwrap();
            let plan = fix
                .as_rewrite()
                .expect("rewrite fix")
                .build(&ctx, &context)
                .expect("build");
            if plan.documents.len() != 1
                || plan.documents[0].uri != current.uri
                || !plan.creates.is_empty()
                || !plan.deletes.is_empty()
            {
                continue;
            }
            let updated = plan.documents[0].apply().expect("apply");
            assert_no_new_parse_errors(&current, &updated, fix.id().as_str());
            assert!(
                !seen.contains(&updated),
                "check_fix_all detected a cycle after {applied} fix(es) on {:?}",
                fix.id()
            );
            applied += 1;
            assert!(
                applied <= MAX_STEPS,
                "check_fix_all exceeded {MAX_STEPS} steps without converging"
            );
            current = Arc::new(TextDocument::new(uri, &updated, current.version + 1));
            stepped = true;
            break;
        }
        if !stepped {
            break;
        }
    }
    assert_eq!(current.source(), after, "check_fix_all");
    applied
}

/// Several inspections run as one, for fixtures spanning inspections that
/// were split from one (the Administration inspections).
pub struct Combined(pub Vec<Arc<dyn Inspection>>);

impl Inspection for Combined {
    fn definition(&self) -> swlsp_lsp::InspectionDefinition {
        let mut definition = self.0[0].definition();
        for inspection in &self.0[1..] {
            definition.problems.extend(inspection.definition().problems);
        }
        definition
    }

    fn inspect(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
        reporter: &mut dyn ProblemReporter,
    ) -> Result<(), BoxError> {
        for inspection in &self.0 {
            inspection.inspect(ctx, document, reporter)?;
        }
        Ok(())
    }

    fn quick_fixes(&self) -> Vec<Arc<dyn QuickFix>> {
        let mut fixes: Vec<Arc<dyn QuickFix>> = Vec::new();
        for fix in self
            .0
            .iter()
            .flat_map(|inspection| inspection.quick_fixes())
        {
            if !fixes.iter().any(|known| known.id() == fix.id()) {
                fixes.push(fix);
            }
        }
        fixes
    }
}
