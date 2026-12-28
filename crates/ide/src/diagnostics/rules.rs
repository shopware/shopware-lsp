//! Composable per-document rule sets and shared URI path filters.
//!
//! Language-neutral building blocks so domains (PHP, JavaScript, Twig, YAML,
//! JSON, XML, SCSS) can add focused rules without duplicating inspection
//! wiring, cancellation checks, path guards, or problem sorting.

use std::sync::Arc;

use swlsp_lsp::{
    BoxError, Context, InspectionDefinition, InspectionSpec, Problem, RuleSpec, TextDocument,
};
use swlsp_textutil::lowercase;

/// Whether `uri` points to a test or fixture file by common PHP/JS conventions.
pub fn is_test_path(uri: &str) -> bool {
    let lower = lowercase(uri);
    lower.split('/').any(|segment| {
        matches!(
            segment,
            "test" | "tests" | "__tests__" | "spec" | "specs" | "fixtures"
        )
    }) || lower.contains(".spec.")
        || lower.contains(".test.")
        || lower.ends_with("test.php")
}

/// Whether `uri` points inside third-party dependencies (`vendor/` or
/// `node_modules/`).
pub fn is_vendor_path(uri: &str) -> bool {
    let lower = lowercase(uri);
    lower
        .split('/')
        .any(|segment| matches!(segment, "vendor" | "node_modules"))
}

/// Declarative path predicate shared by rules and rule sets.
#[derive(Debug, Clone, Default)]
pub struct PathFilter {
    exclude_tests: bool,
    exclude_vendor: bool,
    extensions: Vec<&'static str>,
    require_any: Vec<&'static str>,
    exclude_any: Vec<&'static str>,
}

impl PathFilter {
    pub fn all() -> Self {
        Self::default()
    }

    pub fn exclude_tests(mut self) -> Self {
        self.exclude_tests = true;
        self
    }

    pub fn exclude_vendor(mut self) -> Self {
        self.exclude_vendor = true;
        self
    }

    /// Accepts only URIs ending with one of `extensions` (ASCII
    /// case-insensitive, e.g. `&[".js", ".ts"]`).
    pub fn extensions(mut self, extensions: &[&'static str]) -> Self {
        self.extensions = extensions.to_vec();
        self
    }

    /// Requires the URI (case-insensitive) to contain at least one of `needles`.
    pub fn require_any(mut self, needles: &[&'static str]) -> Self {
        self.require_any = needles.to_vec();
        self
    }

    /// Rejects URIs (case-insensitive) containing any of `needles`.
    pub fn exclude_any(mut self, needles: &[&'static str]) -> Self {
        self.exclude_any = needles.to_vec();
        self
    }

    pub fn matches(&self, uri: &str) -> bool {
        if self.exclude_tests && is_test_path(uri) {
            return false;
        }
        if self.exclude_vendor && is_vendor_path(uri) {
            return false;
        }
        let lower = lowercase(uri);
        if !self.extensions.is_empty() && !self.extensions.iter().any(|ext| lower.ends_with(ext)) {
            return false;
        }
        if !self.require_any.is_empty()
            && !self
                .require_any
                .iter()
                .any(|needle| lower.contains(&lowercase(needle)))
        {
            return false;
        }
        if self
            .exclude_any
            .iter()
            .any(|needle| lower.contains(&lowercase(needle)))
        {
            return false;
        }
        true
    }
}

/// One self-contained rule operating on a language-specific analysis context `C`.
pub trait DocumentRule<C>: Send + Sync {
    /// Every diagnostic rule this check may emit (code, default severity,
    /// opt-in flag, and [`swlsp_lsp::RuleHelp`]).
    fn rules(&self) -> &'static [RuleSpec];

    /// Cheap prefilter on `document` before building the analysis context or
    /// running [`Self::check`].
    fn matches_document(&self, _document: &TextDocument) -> bool {
        true
    }

    /// Runs the rule against `ctx` and appends findings to `out`.
    fn check(&self, ctx: &C, out: &mut Vec<Problem>) -> Result<(), BoxError>;
}

/// Collects every [`RuleSpec`] from `rules` into an [`InspectionDefinition`].
pub fn rule_set_definition(
    spec: InspectionSpec,
    rules: impl IntoIterator<Item = &'static [RuleSpec]>,
) -> InspectionDefinition {
    let all: Vec<RuleSpec> = rules
        .into_iter()
        .flat_map(|slice| slice.iter().copied())
        .collect();
    spec.definition_with_rules(&all)
}

/// Sorts reported problems deterministically by byte span and code.
pub fn sort_problems(problems: &mut [Problem]) {
    problems.sort_by(|left, right| {
        left.range
            .start()
            .cmp(&right.range.start())
            .then_with(|| left.range.end().cmp(&right.range.end()))
            .then_with(|| left.id.cmp(&right.id))
    });
}

/// Runs a slice of [`DocumentRule`]s over a lazily constructed context `C`.
pub fn run_document_rules<C>(
    ctx: &Context,
    document: &Arc<TextDocument>,
    rules: &[Box<dyn DocumentRule<C>>],
    build_context: impl FnOnce() -> Result<Option<C>, BoxError>,
) -> Result<Vec<Problem>, BoxError> {
    let active: Vec<&dyn DocumentRule<C>> = rules
        .iter()
        .map(Box::as_ref)
        .filter(|rule| rule.matches_document(document))
        .collect();
    if active.is_empty() {
        return Ok(Vec::new());
    }
    let Some(rule_ctx) = build_context()? else {
        return Ok(Vec::new());
    };
    let mut problems = Vec::new();
    for rule in active {
        ctx.check()?;
        rule.check(&rule_ctx, &mut problems)?;
    }
    sort_problems(&mut problems);
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_filter_checks_tests_vendor_extensions_and_substrings() {
        assert!(is_test_path("file:///project/tests/Unit/FooTest.php"));
        assert!(is_test_path("file:///project/src/main.spec.ts"));
        assert!(!is_test_path(
            "file:///project/src/Service/OrderService.php"
        ));

        assert!(is_vendor_path("file:///project/vendor/shopware/core/a.php"));
        assert!(is_vendor_path("file:///project/node_modules/pkg/index.js"));
        assert!(!is_vendor_path(
            "file:///project/custom/plugins/MyPlugin/src/a.php"
        ));

        let filter = PathFilter::all()
            .exclude_tests()
            .exclude_vendor()
            .extensions(&[".js", ".ts"])
            .require_any(&["Resources/app/storefront"])
            .exclude_any(&["/storefront/Resources/app/storefront/"]);
        assert!(filter.matches("file:///plugin/src/Resources/app/storefront/src/main.js"));
        assert!(!filter.matches("file:///plugin/src/Resources/app/storefront/src/main.spec.ts"));
        assert!(
            !filter.matches("file:///shopware/src/Storefront/Resources/app/storefront/main.js")
        );
        assert!(!filter.matches("file:///plugin/src/Resources/app/administration/src/main.js"));
    }
}
