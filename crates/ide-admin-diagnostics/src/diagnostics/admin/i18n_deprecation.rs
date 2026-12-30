//! Deprecated Administration i18n calls.

use std::sync::Arc;

use swlsp_admin::twig_vue_expression_source_ranges;
use swlsp_lsp::{BoxError, Context, Problem, TextDocument};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_parser_js::query as jsquery;
use swlsp_parser_js::syntax::{JS_ARRAY, JS_NUMBER, JS_OBJECT};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};
use swlsp_textutil::lowercase;
use swlsp_uriutil::filepath;

use crate::diagnostics::ProblemAnalyzer;
use crate::inspections::{EditPlan, ProblemEditExt};

const DEPRECATED_ADMIN_I18N_TC_CODE: &str = "admin.vue-i18n.tc-deprecated";
const LEGACY_ARGUMENT_ORDER_CODE: &str = "admin.vue-i18n.legacy-argument-order";

/// Mirrors Shopware Administration's `no-tc-translation` ESLint rule for the
/// native JavaScript, Twig and mixed Vue CSTs. It targets calls only, so
/// declarations and references to a property named `$tc` are left untouched.
#[derive(Clone, Debug, Default)]
pub struct AdminI18nDeprecationAnalyzer {
    /// `None` checks every call, whatever the version.
    versions: Option<swlsp_shopware::SupportedVersions>,
}

impl AdminI18nDeprecationAnalyzer {
    pub fn new() -> Self {
        Self::default()
    }

    /// `$t(key, count)` only pluralizes from Shopware 6.7 on (vue-i18n 10),
    /// which also moved the named parameters before the plural count.
    /// With versions, a call passing more than the key is left alone where
    /// the code still has to run on an older Administration.
    pub fn with_versions(mut self, versions: impl Into<swlsp_shopware::SupportedVersions>) -> Self {
        self.versions = Some(versions.into());
        self
    }
}

impl ProblemAnalyzer for AdminI18nDeprecationAnalyzer {
    fn input_revision(&self, _document: &swlsp_lsp::TextDocument) -> Option<u64> {
        Some(0)
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        if !document.uri.contains("Resources/app/administration") {
            return Ok(Vec::new());
        }
        let ext = lowercase(filepath::ext(&document.uri));
        if !matches!(ext.as_str(), ".js" | ".ts" | ".twig" | ".vue") {
            return Ok(Vec::new());
        }
        let plural = self
            .versions
            .as_ref()
            .is_none_or(|versions| versions.minimum_for_uri(&document.uri).at_least(6, 7, 0));
        let source = document.source();
        let mut result = Vec::new();
        if matches!(ext.as_str(), ".js" | ".ts" | ".vue") {
            check_calls(&root, source, 0, plural, &mut result);
        }
        if matches!(ext.as_str(), ".twig" | ".vue") {
            for range in twig_vue_expression_source_ranges(&root, source) {
                ctx.check()?;
                let Some(expression) = source.get(range.start().into()..range.end().into()) else {
                    continue;
                };
                if !expression.contains("$t") {
                    continue;
                }
                // The parentheses keep an object literal from reading as a
                // block. A handler can hold statements, which a parser that
                // tolerates incomplete input still reads inside them.
                let parsed = swlsp_parser_js::parse(&format!("({expression})"));
                check_calls(
                    &parsed.root(),
                    source,
                    i64::from(u32::from(range.start())) - 1,
                    plural,
                    &mut result,
                );
            }
        }
        Ok(result)
    }
}

/// Checks the calls below `root`, whose offsets differ from those of
/// `source` by `shift`.
fn check_calls(
    root: &SyntaxNode,
    source: &str,
    shift: i64,
    plural: bool,
    result: &mut Vec<Problem>,
) {
    let place = |node: &SyntaxNode| -> Option<Place> {
        let range = node.range_trimmed_trivia();
        let offset = |value: TextSize| u32::try_from(i64::from(u32::from(value)) + shift).ok();
        let range = TextRange::new(offset(range.start())?.into(), offset(range.end())?.into());
        let text = source.get(range.start().into()..range.end().into())?;
        Some(Place {
            range,
            text: text.to_owned(),
        })
    };
    for call in jsquery::iter_calls(root, &[]) {
        let Some(name) = jsquery::call_callee(&call)
            .and_then(|callee| jsquery::member_name_node(&callee))
            .and_then(|name| place(&name))
        else {
            continue;
        };
        let deprecated = match name.text.as_str() {
            "$tc" => true,
            "$t" => false,
            _ => continue,
        };
        let nodes: Vec<SyntaxNode> = jsquery::iter_arguments(&call).collect();
        if !plural && (!deprecated || nodes.len() != 1) {
            continue;
        }
        let Some(arguments) = nodes.iter().map(place).collect::<Option<Vec<_>>>() else {
            continue;
        };
        let rewrite = rewrite_arguments(source, &nodes, &arguments, deprecated);
        if deprecated {
            result.push(tc_problem(&name, rewrite));
        } else if !matches!(rewrite, Rewrite::Keep) {
            result.push(argument_order_problem(&name, rewrite));
        }
    }
}

struct Place {
    range: TextRange,
    text: String,
}

/// What `$t()` needs changed in the arguments of a call.
enum Rewrite {
    Keep,
    /// The replacement of arguments.
    Edits(Vec<(TextRange, String, String)>),
    /// The third argument may hold named parameters or a locale.
    Unknown,
}

/// Keys of vue-i18n's `TranslateOptions`. An object of only these keys after
/// a plural count is not a set of named parameters.
const TRANSLATE_OPTIONS: &[&str] = &[
    "list",
    "named",
    "plural",
    "default",
    "locale",
    "missingWarn",
    "fallbackWarn",
    "escapeParameter",
    "resolvedMessage",
    "part",
];

/// `$tc()` and vue-i18n 8 take `(key, plural, named)` and, for `$tc()`, a
/// locale after the plural count. `$t()` takes `(key, named, plural)` and
/// `(key, plural, options)`.
fn rewrite_arguments(source: &str, nodes: &[SyntaxNode], arguments: &[Place], tc: bool) -> Rewrite {
    let replace = |place: &Place, text: String| (place.range, place.text.clone(), text);
    if arguments
        .iter()
        .any(|argument| argument.text.starts_with("..."))
    {
        return Rewrite::Keep;
    }
    if tc && let [_, plural, locale, named] = arguments {
        let range = TextRange::new(plural.range.start(), named.range.end());
        return Rewrite::Edits(vec![(
            range,
            source[usize::from(range.start())..usize::from(range.end())].to_owned(),
            format!(
                "{}, {{ plural: {}, locale: {} }}",
                named.text, plural.text, locale.text
            ),
        )]);
    }
    let [_, plural, named] = arguments else {
        return Rewrite::Keep;
    };
    let (Some(plural_node), Some(named_node)) = (nodes[1].first_child(), nodes[2].first_child())
    else {
        return Rewrite::Keep;
    };
    let is_text = |place: &Place| place.text.starts_with(['\'', '"', '`']);
    if is_text(plural) || matches!(plural_node.kind(), JS_OBJECT | JS_ARRAY) {
        return Rewrite::Keep;
    }
    if is_text(named) {
        return if tc && named_node.range_trimmed_trivia() == nodes[2].range_trimmed_trivia() {
            Rewrite::Edits(vec![replace(
                named,
                format!("{{ locale: {} }}", named.text),
            )])
        } else {
            Rewrite::Keep
        };
    }
    let counted = plural_node.kind() == JS_NUMBER;
    if named_node.kind() != JS_OBJECT {
        return if counted && !matches!(named_node.kind(), JS_NUMBER | JS_ARRAY) {
            Rewrite::Unknown
        } else {
            Rewrite::Keep
        };
    }
    let names: Vec<Option<String>> = jsquery::properties(&named_node)
        .iter()
        .map(jsquery::property_name)
        .collect();
    if names
        .iter()
        .flatten()
        .any(|name| !TRANSLATE_OPTIONS.contains(&name.as_str()))
    {
        return Rewrite::Edits(vec![
            replace(plural, named.text.clone()),
            replace(named, plural.text.clone()),
        ]);
    }
    if counted && (names.iter().any(Option::is_none) || named.text.contains("...")) {
        return Rewrite::Unknown;
    }
    Rewrite::Keep
}

const UNKNOWN_ARGUMENT: &str = "if the third argument holds named parameters, pass them before the plural count: $t(key, named, plural)";

fn with_edits(problem: Problem, title: &str, edits: Vec<(TextRange, String, String)>) -> Problem {
    let plan = edits
        .into_iter()
        .fold(EditPlan::new(title), |plan, (range, old, new)| {
            plan.replace(range, old, new)
        });
    problem.with_edit_plan(plan)
}

fn tc_problem(name: &Place, rewrite: Rewrite) -> Problem {
    let mut problem = warning(
        DEPRECATED_ADMIN_I18N_TC_CODE,
        name.range,
        "Use $t() instead of deprecated $tc(); $t() handles pluralization natively".to_owned(),
    );
    let mut edits = vec![(name.range, name.text.clone(), "$t".to_owned())];
    match rewrite {
        Rewrite::Keep => {}
        Rewrite::Edits(arguments) => edits.extend(arguments),
        Rewrite::Unknown => {
            problem.message = format!("{}; {UNKNOWN_ARGUMENT}", problem.message);
            return problem;
        }
    }
    with_edits(problem, "Replace deprecated $tc() with $t()", edits)
}

fn argument_order_problem(name: &Place, rewrite: Rewrite) -> Problem {
    let problem = |message: String| warning(LEGACY_ARGUMENT_ORDER_CODE, name.range, message);
    match rewrite {
        Rewrite::Edits(edits) => with_edits(
            problem(
                "$t(key, plural, named) is the deprecated vue-i18n 8 argument order; use $t(key, named, plural)"
                    .to_owned(),
            ),
            "Pass the named parameters before the plural count",
            edits,
        ),
        Rewrite::Keep | Rewrite::Unknown => problem(format!(
            "$t(key, plural, named) is the deprecated vue-i18n 8 argument order; {UNKNOWN_ARGUMENT}"
        )),
    }
}

fn warning(code: &str, range: TextRange, message: String) -> Problem {
    Problem {
        id: code.into(),
        range,
        message,
        severity: Some(DiagnosticSeverity::WARNING),
        source: "shopware-lsp".into(),
        ..Problem::default()
    }
}
