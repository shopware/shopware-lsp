//! Check explicit template inputs at their call sites. A types tag describes
//! a partial context, so an extra key alone is never an error.

use std::cell::OnceCell;
use std::collections::HashSet;
use std::sync::{Arc, LazyLock};

use serde::{Deserialize, Serialize};
use swlsp_language::LanguageId;
use swlsp_lsp::{
    BoxError, Context, InspectionScope, InspectionSpec, Problem, TextDocument, bind_fix,
};
use swlsp_php::PhpIndex;
use swlsp_php_semantic::{Snapshot, SymbolKind};
use swlsp_php_types::{Kind, Type};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};
use swlsp_textutil::FoldAsciiMatcher;
use swlsp_twig::{
    IncludeArgument, IncludeCall, PhpAccessResolver, TemplateVariableCatalog, TwigIndexer,
    TypesTagDeclaration, include_calls,
};

use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer, inputs};

const MISSING: &str = "twig.include.missing";
const TYPO: &str = "twig.include.typo";
const TYPE: &str = "twig.include.type";
pub(crate) const INCLUDE_FIX: &str = "twig.correct-include-argument";

static INCLUDE_OR_EMBED: LazyLock<FoldAsciiMatcher> =
    LazyLock::new(|| FoldAsciiMatcher::new(&["include", "embed"]));

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct IncludeEdit {
    pub title: String,
    pub range: TextRange,
    pub replacement: String,
}

pub(crate) struct IncludeAnalyzer {
    pub twig: Arc<TwigIndexer>,
    pub php: Option<PhpIndex>,
}

impl DeclaredAnalyzer for IncludeAnalyzer {
    const INSPECTION: InspectionSpec = InspectionSpec {
        id: "twig.include",
        description: "Missing, misspelled or incompatible arguments to Twig includes and embeds with explicit types declarations.",
        domain: "twig",
        scope: InspectionScope::Framework,
        languages: &[LanguageId::Twig],
        source: "twig",
        codes: &[MISSING, TYPO, TYPE],
    };
}

impl ProblemAnalyzer for IncludeAnalyzer {
    fn input_revision(&self, _: &TextDocument) -> Option<u64> {
        Some(self.twig.revision() + inputs(&self.php))
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        if super::lower_ext(&document.uri) != ".twig"
            || super::member::is_vue_template(&document.uri)
            || !INCLUDE_OR_EMBED.contains_str(document.source())
        {
            return Ok(vec![]);
        }
        let Some(root) = document.root() else {
            return Ok(vec![]);
        };
        let path = swlsp_uriutil::path(&document.uri)?;
        let resolver = OnceCell::new();
        let mut problems = Vec::new();
        for call in include_calls(&root) {
            ctx.check()?;
            let Some(contract) = self
                .twig
                .include_contract(&call.literal, Some((&path, &root)))?
            else {
                continue;
            };
            let check = CallCheck {
                call: &call,
                contract: &contract,
                twig: &self.twig,
                path: &path,
                source: document.source(),
                root: &root,
                resolver: resolver.get_or_init(|| {
                    PhpAccessResolver::new(self.php.as_ref(), Some(&self.twig)).for_document(&root)
                }),
            };
            check.inspect(ctx, &mut problems)?;
        }
        Ok(problems)
    }
}

struct CallCheck<'a> {
    call: &'a IncludeCall,
    contract: &'a TemplateVariableCatalog,
    twig: &'a TwigIndexer,
    path: &'a str,
    source: &'a str,
    root: &'a SyntaxNode,
    resolver: &'a PhpAccessResolver<'a>,
}

impl CallCheck<'_> {
    fn inspect(&self, ctx: &Context, problems: &mut Vec<Problem>) -> Result<(), BoxError> {
        let mut supplied: HashSet<&str> = self
            .call
            .arguments
            .iter()
            .map(|arg| arg.name.as_str())
            .collect();
        for arg in &self.call.arguments {
            ctx.check()?;
            if let Some(parameter) = self.contract.parameters.iter().find(|p| p.name == arg.name) {
                if let Some(problem) = self.type_problem(arg, parameter) {
                    problems.push(problem);
                }
            } else if let Some(parameter) = self.typo(arg, &supplied)? {
                supplied.insert(&parameter.name);
                let name = &parameter.name;
                let replacement = if arg.value.is_none() {
                    format!("{name}: {}", arg.name)
                } else {
                    name.clone()
                };
                problems.push(self.problem(
                    TYPO,
                    arg.range,
                    parameter,
                    format!(
                        "Unknown argument '{}' for '{}'. Did you mean '{name}'?",
                        arg.name, self.contract.template
                    ),
                    Some(IncludeEdit {
                        title: format!("Rename argument '{}' to '{name}'", arg.name),
                        range: arg.range,
                        replacement,
                    }),
                ));
            }
        }
        if self.call.isolated {
            for parameter in &self.contract.parameters {
                ctx.check()?;
                let name = &parameter.name;
                if parameter.optional
                    || supplied.contains(name.as_str())
                    || self.resolver.is_global(name)
                {
                    continue;
                }
                let edit = parameter
                    .parsed_type()
                    .filter(|ty| {
                        self.resolver
                            .can_forward_input(self.path, self.root, self.call, name, ty)
                    })
                    .and_then(|_| self.call.insertion(self.source, name))
                    .map(|(offset, replacement)| IncludeEdit {
                        title: format!("Pass '{name}' to '{}'", self.contract.template),
                        range: TextRange::empty(offset),
                        replacement,
                    });
                problems.push(self.problem(
                    MISSING,
                    self.call.literal.range_trimmed_trivia(),
                    parameter,
                    format!(
                        "Missing required argument '{name}' of type {} for '{}'.",
                        parameter.ty, self.contract.template
                    ),
                    edit,
                ));
            }
        }
        Ok(())
    }

    fn typo(
        &self,
        arg: &IncludeArgument,
        supplied: &HashSet<&str>,
    ) -> Result<Option<&TypesTagDeclaration>, BoxError> {
        let name = &arg.name;
        // A single edit (including a transposition), with exactly one possible
        // correction. Bound the distance computation for arbitrary hash keys.
        if !(3..=100).contains(&name.len())
            || self.contract.variables.iter().any(|v| v.name == *name)
        {
            return Ok(None);
        }
        let mut candidates = self.contract.parameters.iter().filter(|p| {
            !supplied.contains(p.name.as_str())
                && p.name.len().abs_diff(name.len()) <= 1
                && p.name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && strsim::osa_distance(name, &p.name) == 1
        });
        let Some(parameter) = candidates.next() else {
            return Ok(None);
        };
        if candidates.next().is_some()
            || (self.contract.dependencies.iter().any(|dep| dep.propagate)
                && !self
                    .twig
                    .find_template_variable(name, &[&self.contract.template])?
                    .is_empty())
        {
            return Ok(None);
        }
        Ok(Some(parameter))
    }

    fn type_problem(
        &self,
        arg: &IncludeArgument,
        parameter: &TypesTagDeclaration,
    ) -> Option<Problem> {
        let expected = parameter.parsed_type()?;
        let actual = self
            .resolver
            .include_argument_type(self.path, self.root, arg);
        if !incompatible(self.resolver.snapshot(), &actual, &expected) {
            return None;
        }
        let range = arg
            .value
            .as_ref()
            .map_or(arg.range, SyntaxNodeExt::range_trimmed_trivia);
        let edit = unquote_literal(
            self.source
                .get(usize::from(range.start())..usize::from(range.end()))?,
            &expected,
        )
        .map(|literal| IncludeEdit {
            title: format!("Pass {literal} as {expected}"),
            range,
            replacement: literal.to_owned(),
        });
        Some(self.problem(
            TYPE,
            range,
            parameter,
            format!(
                "Argument '{}' for '{}' expects {expected}, got {actual}.",
                arg.name, self.contract.template
            ),
            edit,
        ))
    }

    fn problem(
        &self,
        id: &str,
        range: TextRange,
        parameter: &TypesTagDeclaration,
        message: String,
        edit: Option<IncludeEdit>,
    ) -> Problem {
        Problem {
            id: id.into(),
            range,
            message,
            source: "twig".into(),
            payload: Some(
                serde_json::json!({"target": self.contract.file_path, "argument": parameter.name, "expected": parameter.ty}),
            ),
            fixes: edit
                .into_iter()
                .map(|edit| bind_fix(INCLUDE_FIX, edit))
                .collect(),
            ..Problem::default()
        }
    }
}

/// Report only disjoint known types. For example, a nullable object may still
/// be the requested class, and two interfaces can share implementations.
fn incompatible(snapshot: &Snapshot, actual: &Type, expected: &Type) -> bool {
    use Kind::*;
    if actual.kind() == Union {
        return actual
            .arguments()
            .iter()
            .all(|part| incompatible(snapshot, part, expected));
    }
    if expected.kind() == Union {
        return expected
            .arguments()
            .iter()
            .all(|part| incompatible(snapshot, actual, part));
    }
    let uncertain = |ty: &Type| {
        matches!(
            ty.kind(),
            Unknown
                | Error
                | Never
                | Mixed
                | Template
                | Conditional
                | Intersection
                | SelfType
                | Static
                | Parent
        )
    };
    let relations = snapshot.relations();
    if uncertain(actual)
        || uncertain(expected)
        || relations.is_assignable_to(actual, expected)
        || relations.is_subtype(expected, actual)
    {
        return false;
    }
    let concrete = |ty: &Type| matches!(snapshot.class_views(ty.name()).as_slice(), [class] if class.kind() == SymbolKind::Class);
    let array = |kind| {
        matches!(
            kind,
            Array | NonEmptyArray | ArrayShape | List | NonEmptyList | Iterable
        )
    };
    match (actual.kind(), expected.kind()) {
        (Object, Object) => concrete(actual) && concrete(expected),
        (left, right) if array(left) && array(right) => false,
        (Object, Iterable) | (Iterable, Object) => false,
        _ => true,
    }
}

fn unquote_literal<'a>(text: &'a str, expected: &Type) -> Option<&'a str> {
    let value = text
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .or_else(|| text.strip_prefix('"')?.strip_suffix('"'))?;
    if expected.kind() == Kind::Union {
        return expected
            .arguments()
            .iter()
            .find_map(|part| unquote_for_kind(value, part.kind()));
    }
    unquote_for_kind(value, expected.kind())
}

fn unquote_for_kind(value: &str, kind: Kind) -> Option<&str> {
    match kind {
        Kind::Bool if matches!(value, "true" | "false") => Some(value),
        Kind::Int
            if value
                .parse::<u64>()
                .ok()
                .is_some_and(|n| n <= i64::MAX as u64 && n.to_string() == value) =>
        {
            Some(value)
        }
        _ => None,
    }
}
