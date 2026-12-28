//! Typed inspections: definitions, problems, bound quick fixes and the
//! registry that validates them.
//!
//! Fixes are bound while a problem is reported (IntelliJ's ProblemsHolder
//! model) and travel with the diagnostic in its `data` envelope, so code
//! actions never rediscover the owning fix through provider fan-out.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use swlsp_language::LanguageId;
use swlsp_lsp_protocol as protocol;
use swlsp_rewrite::{Builder, DocumentPlan, Edit, ElementHandle, HandleError, WorkspacePlan};
use swlsp_syntax::{Kind, SyntaxElement, SyntaxNode, TextRange, TextSize};

use crate::context::{BoxError, Context};
use crate::document::TextDocument;

/// Stable diagnostic rule ID; part of the configuration contract.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(transparent)]
pub struct DiagnosticId(pub String);

impl DiagnosticId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for DiagnosticId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl fmt::Display for DiagnosticId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Stable quick-fix ID, unique within its inspection.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(transparent)]
pub struct FixId(pub String);

impl FixId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for FixId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl fmt::Display for FixId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProblemDefinition {
    pub id: DiagnosticId,
    pub source: String,
    pub default_severity: protocol::DiagnosticSeverity,
    pub disabled_by_default: bool,
    /// Inline rule help registered automatically with the inspection; `None`
    /// when help is registered separately through [`crate::Server::register_rule_help`].
    pub help: Option<RuleHelp>,
}

impl ProblemDefinition {
    pub fn new(
        id: impl Into<DiagnosticId>,
        source: impl Into<String>,
        default_severity: protocol::DiagnosticSeverity,
    ) -> Self {
        Self {
            id: id.into(),
            source: source.into(),
            default_severity,
            disabled_by_default: false,
            help: None,
        }
    }

    pub fn from_rule(rule: &RuleSpec, source: impl Into<String>) -> Self {
        Self {
            id: DiagnosticId::from(rule.code),
            source: source.into(),
            default_severity: rule.default_severity,
            disabled_by_default: rule.disabled_by_default,
            help: Some(rule.help),
        }
    }

    pub fn opt_in(mut self) -> Self {
        self.disabled_by_default = true;
        self
    }

    pub fn with_help(mut self, help: RuleHelp) -> Self {
        self.help = Some(help);
        self
    }
}

/// Base GitHub URL of the generated inspection reference.
pub const INSPECTION_REFERENCE_URL: &str =
    "https://github.com/shopware/shopware-lsp/blob/main/docs/inspections.md";

/// GitHub Flavored Markdown heading slug for `### Rule \`<code>\`` in
/// `docs/inspections.md`.
pub fn rule_reference_slug(code: &str) -> String {
    let mut slug = String::from("rule-");
    for ch in code.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            slug.push(ch.to_ascii_lowercase());
        } else if ch == ' ' {
            slug.push('-');
        }
    }
    slug
}

/// Default documentation URL for diagnostic `code` in `docs/inspections.md`.
pub fn rule_reference_url(code: &str) -> String {
    format!("{INSPECTION_REFERENCE_URL}#{}", rule_reference_slug(code))
}

/// What to do about one diagnostic code, for people and agents who meet it:
/// the part of a rule its one-line message cannot carry. Declared next to
/// the rule via [`RuleSpec`] or registered with [`crate::Server::register_rule_help`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleHelp {
    pub code: &'static str,
    /// How to resolve a finding.
    pub fix: &'static str,
    /// What the rule deliberately does not report, so a similar-looking
    /// place without a finding is not a gap; empty when there is nothing
    /// to say.
    pub exceptions: &'static str,
    /// A way to tell the rule that a finding is intended, beyond switching
    /// the code off or suppressing the line; empty when there is none.
    pub opt_out: &'static str,
    /// Specific documentation, migration guide, or GitHub context URL for this
    /// rule; empty falls back to [`rule_reference_url`].
    pub url: &'static str,
}

impl RuleHelp {
    pub const fn new(code: &'static str, fix: &'static str) -> Self {
        Self {
            code,
            fix,
            exceptions: "",
            opt_out: "",
            url: "",
        }
    }

    pub const fn exceptions(mut self, exceptions: &'static str) -> Self {
        self.exceptions = exceptions;
        self
    }

    pub const fn opt_out(mut self, opt_out: &'static str) -> Self {
        self.opt_out = opt_out;
        self
    }

    pub const fn url(mut self, url: &'static str) -> Self {
        self.url = url;
        self
    }

    /// Concrete documentation URL for this rule: its explicit [`Self::url`]
    /// when set, otherwise its section in `docs/inspections.md`.
    pub fn resolved_url(&self) -> String {
        if self.url.is_empty() {
            rule_reference_url(self.code)
        } else {
            self.url.to_owned()
        }
    }
}

/// Complete static declaration of one diagnostic rule: code, default
/// severity, opt-in flag, and user-facing [`RuleHelp`]. Kept beside the
/// analyzer that reports it so metadata cannot drift from the rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleSpec {
    pub code: &'static str,
    pub default_severity: protocol::DiagnosticSeverity,
    pub disabled_by_default: bool,
    pub help: RuleHelp,
}

impl RuleSpec {
    pub const fn new(
        code: &'static str,
        default_severity: protocol::DiagnosticSeverity,
        fix: &'static str,
    ) -> Self {
        Self {
            code,
            default_severity,
            disabled_by_default: false,
            help: RuleHelp::new(code, fix),
        }
    }

    pub const fn warning(code: &'static str, fix: &'static str) -> Self {
        Self::new(code, protocol::DiagnosticSeverity::WARNING, fix)
    }

    pub const fn error(code: &'static str, fix: &'static str) -> Self {
        Self::new(code, protocol::DiagnosticSeverity::ERROR, fix)
    }

    pub const fn info(code: &'static str, fix: &'static str) -> Self {
        Self::new(code, protocol::DiagnosticSeverity::INFORMATION, fix)
    }

    pub const fn hint(code: &'static str, fix: &'static str) -> Self {
        Self::new(code, protocol::DiagnosticSeverity::HINT, fix)
    }

    /// Marks the rule opt-in (`disabled_by_default = true`).
    pub const fn opt_in(mut self) -> Self {
        self.disabled_by_default = true;
        self
    }

    pub const fn exceptions(mut self, exceptions: &'static str) -> Self {
        self.help.exceptions = exceptions;
        self
    }

    pub const fn opt_out(mut self, opt_out: &'static str) -> Self {
        self.help.opt_out = opt_out;
        self
    }

    pub const fn url(mut self, url: &'static str) -> Self {
        self.help.url = url;
        self
    }

    pub fn problem_definition(&self, source: &str) -> ProblemDefinition {
        ProblemDefinition::from_rule(self, source)
    }
}

/// Which clients an inspection is presented to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InspectionScope {
    /// Framework diagnostics, shown to every client.
    #[default]
    Framework,
    /// Core-language diagnostics (syntax, types, imports), hidden from
    /// clients with a framework presentation profile because their IDE
    /// already reports them.
    Language,
}

/// Everything the server needs to know about an inspection, declared next
/// to it: no other table routes, gates or presents it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InspectionDefinition {
    pub id: String,
    /// What the inspection reports, one or two sentences for users: shown
    /// in the configuration catalog and the generated inspection reference.
    pub description: &'static str,
    /// The configuration domain that must be enabled for the inspection to
    /// run (`swlsp_projectconfig::DOMAIN_CATALOG`); empty for none.
    pub domain: &'static str,
    pub scope: InspectionScope,
    pub languages: Vec<LanguageId>,
    pub problems: Vec<ProblemDefinition>,
}

/// The static declaration of an inspection whose diagnostics share one
/// source and default to warnings, kept next to the analyzer that reports
/// them.
#[derive(Debug, Clone, Copy, Default)]
pub struct InspectionSpec {
    pub id: &'static str,
    /// See [`InspectionDefinition::description`].
    pub description: &'static str,
    /// See [`InspectionDefinition::domain`].
    pub domain: &'static str,
    pub scope: InspectionScope,
    pub languages: &'static [LanguageId],
    pub source: &'static str,
    pub codes: &'static [&'static str],
}

impl InspectionSpec {
    /// Starts a framework inspection spec whose rules come from
    /// `DeclaredAnalyzer::RULES` or [`Self::definition_with_rules`].
    pub const fn new(
        id: &'static str,
        description: &'static str,
        domain: &'static str,
        languages: &'static [LanguageId],
        source: &'static str,
    ) -> Self {
        Self {
            id,
            description,
            domain,
            scope: InspectionScope::Framework,
            languages,
            source,
            codes: &[],
        }
    }

    pub const fn scope(mut self, scope: InspectionScope) -> Self {
        self.scope = scope;
        self
    }

    pub const fn codes(mut self, codes: &'static [&'static str]) -> Self {
        self.codes = codes;
        self
    }

    pub fn definition(&self) -> InspectionDefinition {
        self.definition_with_rules(&[])
    }

    pub fn definition_with_rules(&self, rules: &[RuleSpec]) -> InspectionDefinition {
        let mut problems: Vec<ProblemDefinition> = self
            .codes
            .iter()
            .map(|code| {
                ProblemDefinition::new(*code, self.source, protocol::DiagnosticSeverity::WARNING)
            })
            .collect();
        problems.extend(
            rules
                .iter()
                .map(|rule| rule.problem_definition(self.source)),
        );
        InspectionDefinition {
            id: self.id.to_owned(),
            description: self.description,
            domain: self.domain,
            scope: self.scope,
            languages: self.languages.to_vec(),
            problems,
        }
    }
}

/// The source-level suppression comments of one document
/// (`@phpstan-ignore`, `@noinspection`, …).
pub trait Suppressions: Send + Sync {
    /// Whether a comment suppresses diagnostic `code` reported at `offset`.
    fn suppresses(&self, offset: TextSize, code: &DiagnosticId) -> bool;
}

/// Reads the suppression comments of a document in one language. The
/// server applies them to every inspection's problems, so analyzers do not
/// need to know about suppression.
pub type SuppressionReader = Arc<dyn Fn(&TextDocument) -> Box<dyn Suppressions> + Send + Sync>;

/// The byte-oriented representation of one diagnostic.
#[derive(Debug, Clone, Default)]
pub struct Problem {
    pub id: DiagnosticId,
    pub range: TextRange,
    /// The anchor element; defaults to the smallest element covering
    /// `range`.
    pub element: Option<SyntaxElement>,
    pub message: String,
    /// Overrides the definition's default severity.
    pub severity: Option<protocol::DiagnosticSeverity>,
    /// Overrides the definition's source.
    pub source: String,
    pub tags: Vec<protocol::DiagnosticTag>,
    pub related_information: Vec<protocol::DiagnosticRelatedInformation>,
    /// Serializable context for quick fixes.
    pub payload: Option<Value>,
    pub fixes: Vec<BoundFix>,
}

/// Shared lazy removal action provided by analyzer-backed inspections.
pub const REMOVE_ELEMENT_FIX_ID: &str = "remove-reported-element";

impl Problem {
    /// Creates a problem for `code` at `range` with `message`; severity and
    /// source fall back to the inspection's [`ProblemDefinition`].
    pub fn new(
        code: impl Into<DiagnosticId>,
        range: TextRange,
        message: impl Into<String>,
    ) -> Self {
        Self {
            id: code.into(),
            range,
            message: message.into(),
            ..Self::default()
        }
    }

    /// Creates a problem for a declared [`RuleSpec`].
    pub fn from_rule(rule: &RuleSpec, range: TextRange, message: impl Into<String>) -> Self {
        Self::new(rule.code, range, message)
    }

    pub fn with_element(mut self, element: impl Into<SyntaxElement>) -> Self {
        self.element = Some(element.into());
        self
    }

    pub fn with_severity(mut self, severity: protocol::DiagnosticSeverity) -> Self {
        self.severity = Some(severity);
        self
    }

    pub fn with_source(mut self, source: impl Into<String>) -> Self {
        self.source = source.into();
        self
    }

    pub fn with_tag(mut self, tag: protocol::DiagnosticTag) -> Self {
        self.tags.push(tag);
        self
    }

    pub fn with_related(mut self, info: protocol::DiagnosticRelatedInformation) -> Self {
        self.related_information.push(info);
        self
    }

    pub fn with_fix(mut self, fix: BoundFix) -> Self {
        self.fixes.push(fix);
        self
    }

    pub fn with_fixes(mut self, fixes: impl IntoIterator<Item = BoundFix>) -> Self {
        self.fixes.extend(fixes);
        self
    }

    /// Offer removal of a complete statement or declaration. The diagnostic
    /// can still highlight a smaller range, such as the declaration's name.
    pub fn with_removal(mut self, node: swlsp_syntax::SyntaxNode, title: &str) -> Self {
        self.element = Some(node.into());
        self.fixes.push(bind_fix(REMOVE_ELEMENT_FIX_ID, title));
        self
    }

    /// Serializes `payload` into the problem.
    pub fn with_payload<T: Serialize>(mut self, payload: &T) -> Result<Self, BoxError> {
        self.payload = Some(serde_json::to_value(payload)?);
        Ok(self)
    }
}

/// A quick fix bound to one reported problem.
#[derive(Debug, Clone, PartialEq)]
pub struct BoundFix {
    pub id: FixId,
    pub payload: Option<Value>,
    encode_error: Option<String>,
}

/// Binds the fix `id` with a serializable payload . A payload
/// that fails to serialize is reported when the problem is reported.
pub fn bind_fix<T: Serialize>(id: impl Into<FixId>, payload: T) -> BoundFix {
    match serde_json::to_value(payload) {
        Ok(value) => BoundFix {
            id: id.into(),
            payload: Some(value),
            encode_error: None,
        },
        Err(error) => BoundFix {
            id: id.into(),
            payload: None,
            encode_error: Some(error.to_string()),
        },
    }
}

impl BoundFix {
    /// A binding without payload.
    pub fn new(id: impl Into<FixId>) -> Self {
        Self {
            id: id.into(),
            payload: None,
            encode_error: None,
        }
    }

    pub(crate) fn encode_error(&self) -> Option<&str> {
        self.encode_error.as_deref()
    }
}

pub trait ProblemReporter {
    fn report(&mut self, problem: Problem) -> Result<(), BoxError>;
}

pub trait Inspection: Send + Sync {
    fn definition(&self) -> InspectionDefinition;
    fn inspect(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
        reporter: &mut dyn ProblemReporter,
    ) -> Result<(), BoxError>;
    fn quick_fixes(&self) -> Vec<Arc<dyn QuickFix>>;
    /// The combined revision of everything besides `document` that the
    /// inspection reads for it; it may depend on the document (an inspection
    /// that ignores a file can report `Some(0)` for it). While it and the document are unchanged, the server
    /// reuses the inspection's previous diagnostics instead of running it
    /// again. `None`, the default, means the inputs are not declared: the
    /// inspection runs on every refresh. Analyzer-backed inspections derive
    /// it from `ProblemAnalyzer::input_revision` (`swlsp_ide::diagnostics`).
    fn input_revision(&self, _document: &TextDocument) -> Option<u64> {
        None
    }

    /// Files this inspection may report problems in although they are not
    /// open, for workspace diagnostics (`workspace/diagnostic`): rules about
    /// the project as a whole know them from index data. Empty by default.
    fn workspace_paths(&self, _ctx: &Context) -> Vec<String> {
        Vec::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FixResolution {
    /// Edits are computed while listing code actions.
    #[default]
    Eager,
    /// Edits are computed in `codeAction/resolve` when the client supports
    /// it.
    Lazy,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FixPresentation {
    pub title: String,
    pub kind: Option<protocol::CodeActionKind>,
    pub preferred: bool,
    pub resolution: FixResolution,
}

impl FixPresentation {
    /// A preferred, eager quick fix.
    pub fn quick_fix(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            kind: Some(protocol::CodeActionKind::QUICKFIX),
            preferred: true,
            resolution: FixResolution::Eager,
        }
    }

    pub fn preferred(mut self, preferred: bool) -> Self {
        self.preferred = preferred;
        self
    }

    pub fn lazy(mut self) -> Self {
        self.resolution = FixResolution::Lazy;
        self
    }

    pub fn resolution(mut self, resolution: FixResolution) -> Self {
        self.resolution = resolution;
        self
    }
}

/// A quick fix. It is implemented as a structural rewrite
/// ([`RewriteQuickFix`]) or, when editor interaction is genuinely required,
/// as a command ([`CommandQuickFix`]).
pub trait QuickFix: Send + Sync {
    fn id(&self) -> FixId;
    /// `Ok(None)` when the fix is not available for this problem.
    fn present(&self, ctx: &Context, fix: &FixContext)
    -> Result<Option<FixPresentation>, BoxError>;
    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        None
    }
    fn as_command(&self) -> Option<&dyn CommandQuickFix> {
        None
    }
}

/// Compiles a validated structural source rewrite.
pub trait RewriteQuickFix: Send + Sync {
    /// Fix All reapplies a rewrite to the diagnostic document. Rewrites that
    /// edit a different document cannot participate.
    fn supports_fix_all(&self) -> bool {
        true
    }

    fn build(&self, ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError>;
}

/// Resolves to an LSP command for workflows that need user input or editor
/// snippet semantics.
pub trait CommandQuickFix: Send + Sync {
    fn build_command(
        &self,
        ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<protocol::CommandAction>, BoxError>;
}

/// A resolved document: the open snapshot (with its version) or the disk
/// content (without one).
#[derive(Debug, Clone)]
pub struct DocumentSnapshot {
    pub document: Arc<TextDocument>,
    pub version: Option<i32>,
}

pub trait DocumentResolver: Send + Sync {
    fn resolve_document(&self, ctx: &Context, uri: &str) -> Result<DocumentSnapshot, BoxError>;

    /// The open-editor snapshot of `uri`, without reading from disk.
    fn open_document(&self, _uri: &str) -> Option<Arc<TextDocument>> {
        None
    }
}

/// Everything a quick fix receives.
#[derive(Clone)]
pub struct FixContext {
    pub document: Arc<TextDocument>,
    pub diagnostic: protocol::Diagnostic,
    pub anchor: ElementHandle,
    pub problem_payload: Option<Value>,
    pub fix_payload: Option<Value>,
    pub documents: Arc<dyn DocumentResolver>,
}

impl FixContext {
    /// The problem payload; absent or `null` payloads decode to `T::default()`.
    pub fn problem_payload<T: DeserializeOwned + Default>(&self) -> Result<T, BoxError> {
        decode_fix_value(self.problem_payload.as_ref(), "problem payload")
    }

    /// The bound fix payload; absent or `null` payloads decode to
    /// `T::default()`.
    pub fn fix_payload<T: DeserializeOwned + Default>(&self) -> Result<T, BoxError> {
        decode_fix_value(self.fix_payload.as_ref(), "fix payload")
    }

    /// The source text of the fix document.
    pub fn source(&self) -> &str {
        self.document.source()
    }

    /// Resolves the fix anchor against the current document snapshot.
    pub fn resolve_anchor(&self) -> Result<SyntaxElement, BoxError> {
        let Some(language) = self.document.language else {
            return Err(Box::new(HandleError::Stale));
        };
        let Some(tree) = self.document.tree() else {
            return Err(Box::new(HandleError::Missing));
        };
        Ok(self
            .anchor
            .resolve(&self.document.uri, self.document.version, language, tree)?)
    }

    /// Resolves the fix anchor as a syntax node (a token resolves to its parent).
    pub fn resolve_node(&self) -> Result<SyntaxNode, BoxError> {
        match self.resolve_anchor()? {
            SyntaxElement::Node(node) => Ok(node),
            SyntaxElement::Token(token) => token
                .parent()
                .ok_or_else(|| Box::new(HandleError::Stale) as BoxError),
        }
    }

    /// Resolves the anchor or its nearest ancestor of `kind`.
    pub fn resolve_ancestor(&self, kind: Kind) -> Result<SyntaxNode, BoxError> {
        self.resolve_node()?
            .ancestors()
            .find(|node| node.kind() == kind)
            .ok_or_else(|| Box::new(HandleError::Stale) as BoxError)
    }

    /// Converts the diagnostic's UTF-16 protocol range to byte offsets in
    /// `self.document`.
    pub fn diagnostic_range(&self) -> Result<TextRange, BoxError> {
        let index = self.document.line_index();
        let range = self.diagnostic.range;
        let start = index.offset_utf16(range.start.line, range.start.character);
        let end = index.offset_utf16(range.end.line, range.end.character);
        if end < start {
            return Err(format!("invalid range {start}..{end}: end precedes start").into());
        }
        Ok(TextRange::new(TextSize::from(start), TextSize::from(end)))
    }

    /// A versioned single-document plan for `self.document`.
    pub fn single_document_plan(&self, edits: Vec<Edit>) -> WorkspacePlan {
        WorkspacePlan {
            documents: vec![
                DocumentPlan::new(
                    self.document.uri.clone(),
                    Some(self.document.version),
                    self.document.source_arc().clone(),
                    edits,
                )
                .with_line_index(self.document.line_index_arc().clone()),
            ],
            ..WorkspacePlan::default()
        }
    }

    /// Validates `builder` and wraps its edits in a single-document plan.
    pub fn finish_builder(&self, builder: &Builder) -> Result<WorkspacePlan, BoxError> {
        Ok(self.single_document_plan(builder.finish()?))
    }
}

fn decode_fix_value<T: DeserializeOwned + Default>(
    value: Option<&Value>,
    label: &str,
) -> Result<T, BoxError> {
    match value {
        None | Some(Value::Null) => Ok(T::default()),
        Some(value) => {
            T::deserialize(value).map_err(|error| format!("decode {label}: {error}").into())
        }
    }
}

// ---------------------------------------------------------------------------
// Registry and envelopes

pub(crate) const DIAGNOSTIC_ENVELOPE_KEY: &str = "_shopwareLSP";
pub(crate) const DIAGNOSTIC_ENVELOPE_SCHEMA: i64 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct BoundFixEnvelope {
    pub id: FixId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DiagnosticEnvelope {
    pub schema: i64,
    pub inspection: String,
    pub code: DiagnosticId,
    pub uri: String,
    pub document_version: i32,
    pub anchor: ElementHandle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fixes: Vec<BoundFixEnvelope>,
}

pub(crate) struct RegisteredInspection {
    pub inspection: Arc<dyn Inspection>,
    pub definition: InspectionDefinition,
    pub problems: HashMap<DiagnosticId, ProblemDefinition>,
    pub fixes: HashMap<FixId, Arc<dyn QuickFix>>,
}

#[derive(Clone, Default)]
pub(crate) struct InspectionRegistry {
    pub by_id: BTreeMap<String, Arc<RegisteredInspection>>,
    pub by_code: HashMap<DiagnosticId, Arc<RegisteredInspection>>,
    pub by_language: HashMap<LanguageId, Vec<Arc<RegisteredInspection>>>,
}

impl InspectionRegistry {
    pub fn register(&mut self, inspection: Arc<dyn Inspection>) -> Result<(), String> {
        let definition = inspection.definition();
        if definition.id.is_empty() {
            return Err("inspection ID must not be empty".into());
        }
        if self.by_id.contains_key(&definition.id) {
            return Err(format!(
                "inspection {:?} is registered more than once",
                definition.id
            ));
        }
        if definition.languages.is_empty() {
            return Err(format!("inspection {:?} has no languages", definition.id));
        }
        if definition.description.trim().is_empty() {
            return Err(format!("inspection {:?} has no description", definition.id));
        }
        if !definition.domain.is_empty()
            && !swlsp_projectconfig::DOMAIN_CATALOG
                .iter()
                .any(|domain| domain.id == definition.domain)
        {
            return Err(format!(
                "inspection {:?} belongs to unknown domain {:?}",
                definition.id, definition.domain
            ));
        }
        let mut problems = HashMap::new();
        for problem in &definition.problems {
            if problem.id.0.is_empty() {
                return Err(format!(
                    "inspection {:?} has an empty diagnostic ID",
                    definition.id
                ));
            }
            if problem.source.is_empty() {
                return Err(format!("diagnostic {:?} has no source", problem.id.0));
            }
            if let Some(help) = problem.help {
                if help.code != problem.id.0 {
                    return Err(format!(
                        "diagnostic {:?} has mismatched help code {:?}",
                        problem.id.0, help.code
                    ));
                }
                if help.fix.trim().is_empty() {
                    return Err(format!("diagnostic {:?} has empty help text", problem.id.0));
                }
            }
            if problems.contains_key(&problem.id) {
                return Err(format!(
                    "inspection {:?} declares diagnostic {:?} twice",
                    definition.id, problem.id.0
                ));
            }
            if let Some(owner) = self.by_code.get(&problem.id) {
                return Err(format!(
                    "diagnostic {:?} belongs to both {:?} and {:?}",
                    problem.id.0, owner.definition.id, definition.id
                ));
            }
            problems.insert(problem.id.clone(), problem.clone());
        }
        if problems.is_empty() {
            return Err(format!("inspection {:?} has no diagnostics", definition.id));
        }
        let mut fixes: HashMap<FixId, Arc<dyn QuickFix>> = HashMap::new();
        for fix in inspection.quick_fixes() {
            let id = fix.id();
            if id.0.is_empty() {
                return Err(format!(
                    "inspection {:?} has an invalid quick fix",
                    definition.id
                ));
            }
            if fixes.contains_key(&id) {
                return Err(format!(
                    "inspection {:?} declares quick fix {:?} twice",
                    definition.id, id.0
                ));
            }
            fixes.insert(id, fix);
        }
        let mut languages: Vec<LanguageId> = Vec::with_capacity(definition.languages.len());
        for language in &definition.languages {
            if !languages.contains(language) {
                languages.push(*language);
            }
        }
        // Publish only after the complete definition was validated.
        let registered = Arc::new(RegisteredInspection {
            inspection,
            definition,
            problems,
            fixes,
        });
        self.by_id
            .insert(registered.definition.id.clone(), registered.clone());
        for code in registered.problems.keys() {
            self.by_code.insert(code.clone(), registered.clone());
        }
        for language in languages {
            self.by_language
                .entry(language)
                .or_default()
                .push(registered.clone());
        }
        Ok(())
    }

    pub fn inspection(&self, id: &str) -> Option<&Arc<RegisteredInspection>> {
        self.by_id.get(id)
    }

    pub fn for_language(&self, language: Option<LanguageId>) -> &[Arc<RegisteredInspection>] {
        language
            .and_then(|language| self.by_language.get(&language))
            .map_or(&[], Vec::as_slice)
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }
}

pub(crate) fn encode_diagnostic_data(
    envelope: &DiagnosticEnvelope,
) -> Result<Value, serde_json::Error> {
    let metadata = serde_json::to_value(envelope)?;
    let mut data = serde_json::Map::new();
    data.insert(DIAGNOSTIC_ENVELOPE_KEY.to_owned(), metadata);
    Ok(Value::Object(data))
}

pub(crate) fn decode_diagnostic_envelope(
    value: Option<&Value>,
) -> Result<DiagnosticEnvelope, String> {
    let Some(Value::Object(data)) = value else {
        return Err("diagnostic has no Shopware LSP envelope".into());
    };
    let Some(metadata) = data.get(DIAGNOSTIC_ENVELOPE_KEY) else {
        return Err("diagnostic has no Shopware LSP envelope".into());
    };
    let envelope = DiagnosticEnvelope::deserialize(metadata).map_err(|error| error.to_string())?;
    if envelope.schema != DIAGNOSTIC_ENVELOPE_SCHEMA {
        return Err(format!(
            "unsupported diagnostic envelope schema {}",
            envelope.schema
        ));
    }
    Ok(envelope)
}

/// The text of a JSON-decoded diagnostic code (numbers in their JSON
/// form); `None` when the diagnostic has no code.
pub(crate) fn code_string(code: Option<&Value>) -> Option<String> {
    match code {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => Some(value.clone()),
        Some(other) => Some(other.to_string()),
    }
}

pub(crate) fn supports_language(
    definition: &InspectionDefinition,
    language: Option<LanguageId>,
) -> bool {
    language.is_some_and(|language| definition.languages.contains(&language))
}
