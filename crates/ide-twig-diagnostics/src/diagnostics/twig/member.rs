//! Deprecated and missing members accessed in Twig expressions, and the
//! PHP calls those accesses make.

use std::collections::HashSet;
use std::sync::Arc;

use swlsp_language::LanguageId;
use swlsp_lsp::{
    BoxError, Context, InspectionScope, InspectionSpec, Problem, RuleSpec, TextDocument,
};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax::TWIG_ACCESSOR;
use swlsp_php::PhpIndex;
use swlsp_php_semantic::{Flags, Snapshot, Symbol, SymbolKind};
use swlsp_syntax::SyntaxNodeExt;
use swlsp_textutil::lowercase;
use swlsp_twig::{PhpAccessResolver, PhpCallProblemKind, TwigIndexer};

use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer};

const DEPRECATED_TWIG_MEMBER_CODE: &str = "twig.member.deprecated";
const MISSING_TWIG_MEMBER_CODE: &str = "twig.member.missing";
const TWIG_MEMBER_ARGUMENTS_CODE: &str = "twig.member.arguments";
const TWIG_MEMBER_NOT_CALLABLE_CODE: &str = "twig.member.not-callable";
pub const TWIG_MEMBER_NULL_CODE: &str = "twig.member.null";

pub struct TwigMemberDeprecationAnalyzer {
    twig_index: Option<Arc<TwigIndexer>>,
    php_index: Option<PhpIndex>,
}

impl TwigMemberDeprecationAnalyzer {
    pub fn new(twig_index: Option<Arc<TwigIndexer>>, php_index: Option<PhpIndex>) -> Self {
        Self {
            twig_index,
            php_index,
        }
    }
}

impl DeclaredAnalyzer for TwigMemberDeprecationAnalyzer {
    const INSPECTION: InspectionSpec = InspectionSpec {
        id: "twig.member.deprecation",
        description: "Twig member access to deprecated properties and methods.",
        domain: "twig",
        scope: InspectionScope::Framework,
        languages: &[LanguageId::Twig],
        source: "twig",
        codes: &[DEPRECATED_TWIG_MEMBER_CODE],
    };
}

impl ProblemAnalyzer for TwigMemberDeprecationAnalyzer {
    fn input_revision(&self, _document: &swlsp_lsp::TextDocument) -> Option<u64> {
        Some(
            crate::diagnostics::inputs(&self.twig_index)
                + crate::diagnostics::inputs(&self.php_index),
        )
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        let Some(php_index) = &self.php_index else {
            return Ok(Vec::new());
        };
        if !lowercase(&document.uri).ends_with(".twig") || is_vue_template(&document.uri) {
            return Ok(Vec::new());
        }
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        let template_path = swlsp_uriutil::path(&document.uri)?;
        let resolver =
            PhpAccessResolver::new(Some(php_index), self.twig_index.as_deref()).for_document(&root);
        let snapshot = php_index.semantic_snapshot();
        let mut seen = HashSet::new();
        let mut result = Vec::new();
        for accessor in twigquery::iterate_nodes(&root, &[TWIG_ACCESSOR]) {
            if ctx.is_cancelled() {
                return Ok(Vec::new());
            }
            let Some(resolution) = resolver.resolve_accessor(&template_path, &root, &accessor)
            else {
                continue;
            };
            let range = resolution.name_node.range_trimmed_trivia();
            for member in &resolution.members {
                let symbol = &member.symbol;
                if !symbol.flags.has(Flags::DEPRECATED) {
                    continue;
                }
                let key = format!("{}:{:?}", symbol.id.as_str(), range);
                if !seen.insert(key) {
                    continue;
                }
                result.push(Problem {
                    id: DEPRECATED_TWIG_MEMBER_CODE.into(),
                    range,
                    message: deprecated_twig_member_message(&snapshot, symbol),
                    fixes: if resolver.can_delegate_search_read(
                        &template_path,
                        &root,
                        &accessor,
                        &resolution,
                    ) {
                        let replacement = format!("entities.{}", resolution.name);
                        vec![swlsp_ide::inspections::rewrite_node_fix(
                            format!("Use `{replacement}` on the search result"),
                            &resolution.name,
                            replacement,
                            false,
                        )]
                    } else {
                        Vec::new()
                    },
                    source: "twig".into(),
                    severity: Some(protocol::DiagnosticSeverity::HINT),
                    tags: vec![protocol::DiagnosticTag::DEPRECATED],
                    ..Problem::default()
                });
            }
        }
        Ok(result)
    }
}

fn deprecated_twig_member_message(snapshot: &Snapshot, symbol: &Symbol) -> String {
    let mut class_name = snapshot
        .symbol(symbol.container.as_str())
        .map(|container| container.name.to_string())
        .unwrap_or_default();
    if class_name.is_empty() {
        let fully_qualified: &str = &symbol.fully_qualified;
        let first = fully_qualified.split("::").next().unwrap_or_default();
        let first = first.strip_prefix('\\').unwrap_or(first);
        class_name = match first.rfind('\\') {
            Some(separator) => first[separator + 1..].to_owned(),
            None => first.to_owned(),
        };
    }
    let name: &str = &symbol.name;
    match symbol.kind {
        SymbolKind::Method => format!("Method '{class_name}::{name}' is deprecated"),
        SymbolKind::Property => format!(
            "Field '{class_name}::${}' is deprecated",
            name.strip_prefix('$').unwrap_or(name)
        ),
        _ => format!("Element '{class_name}::{name}' is deprecated"),
    }
}

pub struct TwigMemberMissingAnalyzer {
    twig_index: Option<Arc<TwigIndexer>>,
    php_index: Option<PhpIndex>,
}

impl TwigMemberMissingAnalyzer {
    pub fn new(twig_index: Option<Arc<TwigIndexer>>, php_index: Option<PhpIndex>) -> Self {
        Self {
            twig_index,
            php_index,
        }
    }
}

impl DeclaredAnalyzer for TwigMemberMissingAnalyzer {
    const INSPECTION: InspectionSpec = InspectionSpec {
        id: "twig.member.missing",
        description: "Twig member access to properties and methods the variable's type does not have.",
        domain: "twig",
        scope: InspectionScope::Framework,
        languages: &[LanguageId::Twig],
        source: "twig",
        codes: &[MISSING_TWIG_MEMBER_CODE],
    };
}

impl ProblemAnalyzer for TwigMemberMissingAnalyzer {
    fn input_revision(&self, _document: &swlsp_lsp::TextDocument) -> Option<u64> {
        Some(
            crate::diagnostics::inputs(&self.twig_index)
                + crate::diagnostics::inputs(&self.php_index),
        )
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        let Some(php_index) = &self.php_index else {
            return Ok(Vec::new());
        };
        if !lowercase(&document.uri).ends_with(".twig") || is_vue_template(&document.uri) {
            return Ok(Vec::new());
        }
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        let template_path = swlsp_uriutil::path(&document.uri)?;
        let resolver =
            PhpAccessResolver::new(Some(php_index), self.twig_index.as_deref()).for_document(&root);
        let mut result = Vec::new();
        for accessor in twigquery::iterate_nodes(&root, &[TWIG_ACCESSOR]) {
            if ctx.is_cancelled() {
                return Ok(Vec::new());
            }
            if let Some(fields) = resolver.translated_fields(&template_path, &root, &accessor)
                && let Some(node) = swlsp_twig::accessor_member_name_node(&accessor)
            {
                let text = node.text_string();
                let name = text.trim();
                let candidates: Vec<_> = fields.into_iter().map(|field| field.name).collect();
                if !name.is_empty()
                    && !candidates.iter().any(|key| key == name)
                    && let Some(suggestion) = swlsp_suggestion::similar(name, &candidates).first()
                {
                    result.push(Problem {
                        id: MISSING_TWIG_MEMBER_CODE.into(),
                        range: node.range_trimmed_trivia(),
                        message: format!(
                            "Unknown translated field '{name}'. Did you mean '{suggestion}'?"
                        ),
                        source: "twig".into(),
                        severity: Some(protocol::DiagnosticSeverity::WARNING),
                        ..Problem::default()
                    });
                }
                continue;
            }
            let Some(resolution) = resolver.inspect_accessor(&template_path, &root, &accessor)
            else {
                continue;
            };
            if !resolution.members.is_empty() {
                continue;
            }
            result.push(Problem {
                id: MISSING_TWIG_MEMBER_CODE.into(),
                range: resolution.name_node.range_trimmed_trivia(),
                message: format!(
                    "Field or method '{}' not found on {}",
                    resolution.name, resolution.receiver
                ),
                source: "twig".into(),
                severity: Some(protocol::DiagnosticSeverity::WARNING),
                ..Problem::default()
            });
        }
        Ok(result)
    }
}

pub struct TwigMemberCallAnalyzer {
    twig_index: Option<Arc<TwigIndexer>>,
    php_index: Option<PhpIndex>,
}

impl TwigMemberCallAnalyzer {
    pub fn new(twig_index: Option<Arc<TwigIndexer>>, php_index: Option<PhpIndex>) -> Self {
        Self {
            twig_index,
            php_index,
        }
    }
}

impl DeclaredAnalyzer for TwigMemberCallAnalyzer {
    const INSPECTION: InspectionSpec = InspectionSpec {
        id: "twig.member.call",
        description: "PHP method calls from Twig whose arguments match no method of the variable's type.",
        domain: "twig",
        scope: InspectionScope::Framework,
        languages: &[LanguageId::Twig],
        source: "twig",
        codes: &[TWIG_MEMBER_ARGUMENTS_CODE, TWIG_MEMBER_NOT_CALLABLE_CODE],
    };
}

impl ProblemAnalyzer for TwigMemberCallAnalyzer {
    fn input_revision(&self, _document: &swlsp_lsp::TextDocument) -> Option<u64> {
        Some(
            crate::diagnostics::inputs(&self.twig_index)
                + crate::diagnostics::inputs(&self.php_index),
        )
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        let Some(php_index) = &self.php_index else {
            return Ok(Vec::new());
        };
        if !lowercase(&document.uri).ends_with(".twig") || is_vue_template(&document.uri) {
            return Ok(Vec::new());
        }
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        let template_path = swlsp_uriutil::path(&document.uri)?;
        let resolver =
            PhpAccessResolver::new(Some(php_index), self.twig_index.as_deref()).for_document(&root);
        let mut result = Vec::new();
        for accessor in twigquery::iterate_nodes(&root, &[TWIG_ACCESSOR]) {
            if ctx.is_cancelled() {
                return Ok(Vec::new());
            }
            let Some(problem) = resolver.inspect_call(&template_path, &root, &accessor) else {
                continue;
            };
            result.push(Problem {
                id: match problem.kind {
                    PhpCallProblemKind::Arguments => TWIG_MEMBER_ARGUMENTS_CODE,
                    PhpCallProblemKind::NotCallable => TWIG_MEMBER_NOT_CALLABLE_CODE,
                }
                .into(),
                range: problem.name_node.range_trimmed_trivia(),
                message: problem.message,
                source: "twig".into(),
                severity: Some(protocol::DiagnosticSeverity::WARNING),
                ..Problem::default()
            });
        }
        Ok(result)
    }
}

/// Member access on a value that can be null.
pub struct TwigNullAccessAnalyzer {
    twig_index: Option<Arc<TwigIndexer>>,
    php_index: Option<PhpIndex>,
}

impl TwigNullAccessAnalyzer {
    pub fn new(twig_index: Option<Arc<TwigIndexer>>, php_index: Option<PhpIndex>) -> Self {
        Self {
            twig_index,
            php_index,
        }
    }
}

const NULL_ACCESS_RULE: RuleSpec = RuleSpec::warning(
    TWIG_MEMBER_NULL_CODE,
    "Rule null out before the access: wrap it in {% if value %}, use the null-safe \
     accessor (value?.member, Twig 3.23), or give a fallback with ?? or |default.",
)
.opt_in()
.exceptions(
    "Off by default: Twig yields null for an attribute of null unless strict_variables \
     is on. Accesses inside `is defined`, the left side of ??, the input of |default \
     and a ?. chain are not reported; neither are values of unknown type.",
)
.opt_out("Leave the rule disabled when the project does not run with strict_variables.");

impl DeclaredAnalyzer for TwigNullAccessAnalyzer {
    const INSPECTION: InspectionSpec = InspectionSpec::new(
        "twig.member.nullable",
        "Twig member access on a value that can be null, where no condition around it rules null out: an error under strict_variables. Opt-in.",
        "twig",
        &[LanguageId::Twig],
        "twig",
    );
    const RULES: &'static [RuleSpec] = &[NULL_ACCESS_RULE];
}

impl ProblemAnalyzer for TwigNullAccessAnalyzer {
    fn input_revision(&self, _document: &swlsp_lsp::TextDocument) -> Option<u64> {
        Some(
            crate::diagnostics::inputs(&self.twig_index)
                + crate::diagnostics::inputs(&self.php_index),
        )
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        let Some(php_index) = &self.php_index else {
            return Ok(Vec::new());
        };
        if !lowercase(&document.uri).ends_with(".twig") || is_vue_template(&document.uri) {
            return Ok(Vec::new());
        }
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        let template_path = swlsp_uriutil::path(&document.uri)?;
        let resolver =
            PhpAccessResolver::new(Some(php_index), self.twig_index.as_deref()).for_document(&root);
        let mut result = Vec::new();
        for accessor in twigquery::iterate_nodes(&root, &[TWIG_ACCESSOR]) {
            if ctx.is_cancelled() {
                return Ok(Vec::new());
            }
            let Some(resolution) = resolver.inspect_null_access(&template_path, &root, &accessor)
            else {
                continue;
            };
            result.push(Problem {
                id: TWIG_MEMBER_NULL_CODE.into(),
                range: resolution.name_node.range_trimmed_trivia(),
                message: format!(
                    "'{}' is read from {}, which can be null",
                    resolution.name, resolution.receiver
                ),
                source: "twig".into(),
                severity: Some(protocol::DiagnosticSeverity::WARNING),
                ..Problem::default()
            });
        }
        Ok(result)
    }
}

/// Administration templates are Vue templates in Twig block syntax: their
/// `{{ app.name }}` is a Vue expression over component state, not an access
/// to a Twig variable (such as the `app` global) with a PHP type.
pub(super) fn is_vue_template(uri: &str) -> bool {
    uri.contains("/Resources/app/administration/")
}
