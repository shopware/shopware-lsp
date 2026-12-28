//! Composable PHP rule sets and lazy per-document analysis context.
//!
//! Instead of writing a bespoke [`ProblemAnalyzer`] + `BoundInspection` per
//! check (each repeating language guards, `NameResolver` creation, CST scans,
//! `swlsp_lsp_phpanalysis::for_document`, and `input_revision`), implement
//! [`PhpRule`] and combine rules in a [`PhpRuleSet`].

use std::cell::OnceCell;
use std::sync::Arc;

use swlsp_ide::diagnostics::{PathFilter, ProblemAnalyzer, inputs, sort_problems};
use swlsp_language::LanguageId;
use swlsp_lsp::{
    BoxError, Context, Inspection, InspectionDefinition, InspectionSpec, Problem, RuleSpec,
    TextDocument,
};
use swlsp_lsp_phpanalysis::State as PhpAnalysisState;
use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::{
    PHP_ATTRIBUTE, PHP_FUNCTION_CALL, PHP_MEMBER_CALL, PHP_METHOD_DECLARATION, PHP_NAME,
    PHP_OBJECT_CREATION, PHP_SCOPED_CALL, PHP_STRING, PHP_VARIABLE,
};
use swlsp_php::{DocumentTypeExt as _, NameResolver, PhpIndex};
use swlsp_php_semantic::Snapshot;
use swlsp_php_types::Type;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_textutil::{eq_ignore_case, lowercase};

use crate::diagnostics::common::{call_target_name, php_type_is_subtype};
use crate::inspections::new_php_inspection;

/// Shared, lazily populated per-document context passed to every [`PhpRule`]
/// in a [`PhpRuleSet`].
///
/// Syntax-only rules never trigger PHP semantic analysis; semantic rules share
/// one memoized [`PhpAnalysisState`], one [`NameResolver`], and cached CST
/// node lists.
pub struct PhpRuleContext<'a> {
    pub ctx: &'a Context,
    pub document: &'a Arc<TextDocument>,
    pub root: SyntaxNode,
    php_index: Option<&'a PhpIndex>,
    analysis: OnceCell<Option<Arc<PhpAnalysisState>>>,
    resolver: OnceCell<NameResolver>,
    namespace: OnceCell<String>,
    classes: OnceCell<Vec<SyntaxNode>>,
    methods: OnceCell<Vec<SyntaxNode>>,
    function_calls: OnceCell<Vec<SyntaxNode>>,
    member_calls: OnceCell<Vec<SyntaxNode>>,
    scoped_calls: OnceCell<Vec<SyntaxNode>>,
    object_creations: OnceCell<Vec<SyntaxNode>>,
    attributes: OnceCell<Vec<SyntaxNode>>,
    variables: OnceCell<Vec<SyntaxNode>>,
    strings: OnceCell<Vec<SyntaxNode>>,
}

impl<'a> PhpRuleContext<'a> {
    pub fn new(
        ctx: &'a Context,
        document: &'a Arc<TextDocument>,
        root: SyntaxNode,
        php_index: Option<&'a PhpIndex>,
    ) -> Self {
        Self {
            ctx,
            document,
            root,
            php_index,
            analysis: OnceCell::new(),
            resolver: OnceCell::new(),
            namespace: OnceCell::new(),
            classes: OnceCell::new(),
            methods: OnceCell::new(),
            function_calls: OnceCell::new(),
            member_calls: OnceCell::new(),
            scoped_calls: OnceCell::new(),
            object_creations: OnceCell::new(),
            attributes: OnceCell::new(),
            variables: OnceCell::new(),
            strings: OnceCell::new(),
        }
    }

    pub fn source(&self) -> &str {
        self.document.source()
    }

    pub fn uri(&self) -> &str {
        &self.document.uri
    }

    pub fn php_index(&self) -> Option<&'a PhpIndex> {
        self.php_index
    }

    /// Trimmed source slice of `node` without allocating a `String`.
    pub fn node_text(&self, node: &SyntaxNode) -> &str {
        let range = node.range_trimmed_trivia();
        self.source()
            .get(usize::from(range.start())..usize::from(range.end()))
            .unwrap_or("")
    }

    /// Lazily resolves the linked PHP semantic analysis for this document.
    pub fn analysis(&self) -> Result<Option<&Arc<PhpAnalysisState>>, BoxError> {
        if let Some(cached) = self.analysis.get() {
            return Ok(cached.as_ref());
        }
        let state = match self.php_index {
            Some(index) => swlsp_lsp_phpanalysis::for_document(index, self.document)?,
            None => None,
        };
        let _ = self.analysis.set(state);
        Ok(self.analysis.get().and_then(Option::as_ref))
    }

    pub fn snapshot(&self) -> Result<Option<&Snapshot>, BoxError> {
        Ok(self.analysis()?.map(|state| state.snapshot.as_ref()))
    }

    /// File-local PHP name resolver (built once per document).
    pub fn resolver(&self) -> &NameResolver {
        self.resolver.get_or_init(|| NameResolver::new(&self.root))
    }

    /// File namespace without leading/trailing backslashes.
    pub fn namespace(&self) -> &str {
        self.namespace.get_or_init(|| {
            phpquery::namespace(&self.root)
                .trim_matches('\\')
                .to_owned()
        })
    }

    /// Resolves `raw` through `use` imports and current namespace, without a
    /// leading backslash.
    pub fn resolve_name(&self, raw: &str) -> String {
        let resolved = self.resolver().resolve(raw.trim());
        resolved.trim_matches('\\').to_owned()
    }

    /// Inferred PHP type of `node`, or `None` when PHP analysis is unavailable.
    pub fn type_of(&self, node: &SyntaxNode) -> Result<Option<Type>, BoxError> {
        Ok(self
            .analysis()?
            .map(|state| state.document.type_of(node).ty))
    }

    /// Whether `expression` has an object type that is a subtype of `target_class`.
    pub fn is_subtype_of(
        &self,
        expression: &SyntaxNode,
        target_class: &str,
    ) -> Result<bool, BoxError> {
        let Some(state) = self.analysis()? else {
            return Ok(false);
        };
        let ty = state.document.type_of(expression).ty;
        Ok(php_type_is_subtype(
            &ty,
            Some(state.snapshot.as_ref()),
            target_class,
        ))
    }

    /// Whether `class` declaration is a subtype of `target_class`.
    pub fn class_is_subtype_of(
        &self,
        class: &SyntaxNode,
        target_class: &str,
    ) -> Result<bool, BoxError> {
        let Some(snapshot) = self.snapshot()? else {
            return Ok(false);
        };
        let name = phpquery::class_name(class);
        if name.is_empty() {
            return Ok(false);
        }
        let fqcn = if self.namespace().is_empty() {
            name
        } else {
            format!("{}\\{name}", self.namespace())
        };
        Ok(snapshot.is_subtype_of(&fqcn, target_class))
    }

    /// Fully qualified attribute class name (without leading backslash).
    pub fn attribute_fqcn(&self, attribute: &SyntaxNode) -> String {
        self.resolve_name(&phpquery::attribute_name(attribute))
    }

    /// Whether `owner` (class, method, property, parameter) carries attribute `fqcn`.
    pub fn has_attribute(&self, owner: &SyntaxNode, fqcn: &str) -> bool {
        let target = fqcn.trim_matches('\\');
        phpquery::attributes(owner)
            .iter()
            .any(|attr| eq_ignore_case(&self.attribute_fqcn(attr), target))
    }

    /// Lowercase name of an unqualified or `\global` PHP function call; `None`
    /// for namespaced calls (`Foo\bar()`) or dynamic calls (`$fn()`).
    pub fn global_function_name(&self, call: &SyntaxNode) -> Option<String> {
        let target = call_target_name(call)?;
        if target.kind() != PHP_NAME {
            return None;
        }
        let raw = self.node_text(&target);
        if raw.is_empty() {
            return None;
        }
        let trimmed = raw.strip_prefix('\\').unwrap_or(raw);
        if trimmed.contains('\\') {
            return None;
        }
        Some(lowercase(trimmed))
    }

    pub fn classes(&self) -> &[SyntaxNode] {
        self.classes.get_or_init(|| phpquery::classes(&self.root))
    }

    pub fn methods(&self) -> &[SyntaxNode] {
        self.methods
            .get_or_init(|| phpquery::nodes(&self.root, &[PHP_METHOD_DECLARATION]))
    }

    pub fn function_calls(&self) -> &[SyntaxNode] {
        self.function_calls
            .get_or_init(|| phpquery::nodes(&self.root, &[PHP_FUNCTION_CALL]))
    }

    pub fn member_calls(&self) -> &[SyntaxNode] {
        self.member_calls
            .get_or_init(|| phpquery::nodes(&self.root, &[PHP_MEMBER_CALL]))
    }

    pub fn scoped_calls(&self) -> &[SyntaxNode] {
        self.scoped_calls
            .get_or_init(|| phpquery::nodes(&self.root, &[PHP_SCOPED_CALL]))
    }

    pub fn object_creations(&self) -> &[SyntaxNode] {
        self.object_creations
            .get_or_init(|| phpquery::nodes(&self.root, &[PHP_OBJECT_CREATION]))
    }

    pub fn attributes(&self) -> &[SyntaxNode] {
        self.attributes
            .get_or_init(|| phpquery::nodes(&self.root, &[PHP_ATTRIBUTE]))
    }

    pub fn variables(&self) -> &[SyntaxNode] {
        self.variables
            .get_or_init(|| phpquery::nodes(&self.root, &[PHP_VARIABLE]))
    }

    pub fn strings(&self) -> &[SyntaxNode] {
        self.strings
            .get_or_init(|| phpquery::nodes(&self.root, &[PHP_STRING]))
    }
}

/// One modular PHP diagnostic rule plugged into a [`PhpRuleSet`].
pub trait PhpRule: Send + Sync {
    /// Rules this check declares (codes, default severities, opt-in flags, and
    /// inline [`swlsp_lsp::RuleHelp`]).
    fn rules(&self) -> &'static [RuleSpec];

    /// Whether this rule reads `PhpIndex` or semantic types. `PhpRuleSet`
    /// derives `input_revision` automatically from its rules.
    fn needs_php_index(&self) -> bool {
        false
    }

    /// Cheap prefilter on `document` before parsing or running `check`.
    fn matches_document(&self, _document: &TextDocument) -> bool {
        true
    }

    /// Inspects `ctx` and appends findings (with optional built-in edits or
    /// [`crate::diagnostics::PhpEditPlan`] fixes) to `out`.
    fn check(&self, ctx: &PhpRuleContext<'_>, out: &mut Vec<Problem>) -> Result<(), BoxError>;
}

type ExtraRevision = Box<dyn Fn(&TextDocument) -> u64 + Send + Sync>;

/// Runs a collection of [`PhpRule`]s under one [`InspectionSpec`], sharing a
/// single [`PhpRuleContext`] per document and automatically deriving both the
/// [`InspectionDefinition`] (with all inline [`swlsp_lsp::RuleHelp`]) and
/// `input_revision`.
pub struct PhpRuleSet {
    spec: InspectionSpec,
    php_index: Option<PhpIndex>,
    path_filter: PathFilter,
    rules: Vec<Box<dyn PhpRule>>,
    extra_revision: Option<ExtraRevision>,
}

impl PhpRuleSet {
    pub fn new(spec: InspectionSpec, php_index: Option<PhpIndex>) -> Self {
        Self {
            spec,
            php_index,
            path_filter: PathFilter::all(),
            rules: Vec::new(),
            extra_revision: None,
        }
    }

    /// Restricts the rule set to documents matching `filter`.
    pub fn with_path_filter(mut self, filter: PathFilter) -> Self {
        self.path_filter = filter;
        self
    }

    /// Adds a [`PhpRule`] to this rule set.
    pub fn with_rule<R: PhpRule + 'static>(mut self, rule: R) -> Self {
        self.rules.push(Box::new(rule));
        self
    }

    /// Adds an extra revision contribution (e.g. a non-PHP index or version
    /// source read by one of the rules).
    pub fn with_extra_revision(
        mut self,
        revision: impl Fn(&TextDocument) -> u64 + Send + Sync + 'static,
    ) -> Self {
        self.extra_revision = Some(Box::new(revision));
        self
    }

    /// The [`InspectionDefinition`] built from `spec` plus every registered
    /// rule's [`RuleSpec`]s.
    pub fn definition(&self) -> InspectionDefinition {
        let all: Vec<RuleSpec> = self
            .rules
            .iter()
            .flat_map(|rule| rule.rules().iter().copied())
            .collect();
        self.spec.definition_with_rules(&all)
    }

    /// Wraps this rule set as a ready-to-register PHP [`Inspection`] with all
    /// built-in fixes (`PhpEditFix`, `ClassConstantFix`, `EditFix`,
    /// `RevalidatedEditFix`, `RewriteNodeFix`, `SuggestionFix`, `RemoveElement`).
    pub fn into_inspection(self) -> Arc<dyn Inspection> {
        let definition = self.definition();
        new_php_inspection(definition, vec![Arc::new(self)])
    }

    fn needs_php_index(&self) -> bool {
        self.rules.iter().any(|rule| rule.needs_php_index())
    }
}

impl ProblemAnalyzer for PhpRuleSet {
    fn input_revision(&self, document: &TextDocument) -> Option<u64> {
        if document.language != Some(LanguageId::Php) || !self.path_filter.matches(&document.uri) {
            return Some(0);
        }
        let mut rev = if self.needs_php_index() {
            inputs(&self.php_index)
        } else {
            0
        };
        if let Some(extra) = &self.extra_revision {
            rev = rev.wrapping_add(extra(document));
        }
        Some(rev)
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        if document.language != Some(LanguageId::Php) || !self.path_filter.matches(&document.uri) {
            return Ok(Vec::new());
        }
        let active: Vec<&dyn PhpRule> = self
            .rules
            .iter()
            .map(Box::as_ref)
            .filter(|rule| rule.matches_document(document))
            .collect();
        if active.is_empty() {
            return Ok(Vec::new());
        }
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        let rule_ctx = PhpRuleContext::new(ctx, document, root, self.php_index.as_ref());
        let mut problems = Vec::new();
        for rule in active {
            ctx.check()?;
            rule.check(&rule_ctx, &mut problems)?;
        }
        sort_problems(&mut problems);
        Ok(problems)
    }
}
