//! Large components registered with their configuration instead of a dynamic
//! import. The Administration mounts either form through
//! `defineAsyncComponent`, so a configuration in the entry bundle gains
//! nothing: every page load downloads it, used or not.

use std::sync::Arc;

use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionScope, InspectionSpec, Problem, TextDocument};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_parser_js::query as jsquery;
use swlsp_parser_js::syntax::{
    JS_CALL_EXPRESSION, JS_IDENTIFIER, JS_IMPORT_STATEMENT, JS_OBJECT, JS_STRING,
    JS_VARIABLE_DECLARATION, TK_IDENTIFIER,
};
use swlsp_shopware::SupportedVersions;
use swlsp_syntax::{SyntaxElement, SyntaxNode, SyntaxNodeExt};
use swlsp_textutil::lowercase;
use swlsp_uriutil::filepath;

use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer};

pub const ADMIN_SYNC_REGISTRATION_CODE: &str = "admin.component.sync-registration";

/// The bytes of script and templates from which a component is worth its own
/// chunk. In 33 public extensions, 94 of 201 inline `register()` and
/// `extend()` calls reach it, and they hold about 90% of the inline source.
/// Below it are mostly CMS previews and thin wrappers, where a request of
/// its own costs more than the download it saves.
pub const HEAVY_COMPONENT_BYTES: u64 = 4 * 1024;

#[derive(Clone)]
pub struct AdminComponentLoadingAnalyzer {
    versions: SupportedVersions,
}

impl AdminComponentLoadingAnalyzer {
    pub fn new(versions: impl Into<SupportedVersions>) -> Self {
        Self {
            versions: versions.into(),
        }
    }
}

impl DeclaredAnalyzer for AdminComponentLoadingAnalyzer {
    const INSPECTION: InspectionSpec = InspectionSpec {
        id: "shopware.admin.component_loading",
        description: "Large Administration components registered with their configuration instead of a dynamic import, so that every page load of the Administration downloads them.",
        domain: "administration",
        scope: InspectionScope::Framework,
        languages: &[LanguageId::JavaScript],
        source: "shopware-lsp",
        codes: &[ADMIN_SYNC_REGISTRATION_CODE],
    };
}

impl ProblemAnalyzer for AdminComponentLoadingAnalyzer {
    fn input_revision(&self, document: &TextDocument) -> Option<u64> {
        if !is_extension_source(&document.uri) || !document.source().contains(".twig") {
            return Some(0);
        }
        // The size of the imported templates is all that is read from disk.
        let root = document.root()?;
        Some(
            twig_imports(&root, &document.uri)
                .iter()
                .fold(1, |revision: u64, import| {
                    revision.wrapping_mul(31).wrapping_add(import.size)
                }),
        )
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        // Shopware 6.4 takes a function only behind a feature flag.
        if !is_extension_source(&document.uri)
            || !document.source().contains("Component.")
            || !self
                .versions
                .minimum_for_uri(&document.uri)
                .at_least(6, 5, 0)
        {
            return Ok(Vec::new());
        }
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        let templates = twig_imports(&root, &document.uri);
        let mut problems = Vec::new();
        for call in jsquery::iter_calls(&root, &[]) {
            ctx.check()?;
            let Some(registration) = SyncRegistration::from_call(&root, &call) else {
                continue;
            };
            let configuration = &registration.configuration;
            let script = u64::from(u32::from(configuration.range_trimmed_trivia().len()));
            let template: u64 = templates
                .iter()
                .filter(|import| mentions(configuration, &import.binding))
                .map(|import| import.size)
                .sum();
            let size = script + template;
            if size < HEAVY_COMPONENT_BYTES
                || is_marked_sync(&root, &jsquery::string_value(&registration.name))
            {
                continue;
            }
            problems.push(Problem {
                id: ADMIN_SYNC_REGISTRATION_CODE.into(),
                range: registration.name.range_trimmed_trivia(),
                element: Some(SyntaxElement::Node(registration.name.clone())),
                message: format!(
                    "Component '{}' puts {} KB of script and template into the bundle every Administration page load downloads; register it with a dynamic import, () => import('…')",
                    jsquery::string_value(&registration.name),
                    size.div_ceil(1024)
                ),
                severity: Some(DiagnosticSeverity::INFORMATION),
                source: "shopware-lsp".into(),
                ..Problem::default()
            });
        }
        Ok(problems)
    }
}

/// A script of an extension's Administration. The Administration itself
/// decides which of its components load on boot, and specs register stubs.
fn is_extension_source(uri: &str) -> bool {
    let uri = lowercase(uri);
    matches!(filepath::ext(&uri), ".js" | ".ts")
        && uri.contains("/resources/app/administration/")
        && !uri.contains("/administration/resources/app/administration/")
        && !filepath::base_name(&uri).contains(".spec.")
}

/// `Component.register()` or `Component.extend()` with a configuration
/// object. `Component.override()` is left out: Shopware indexes the blocks
/// of an override's template at registration only for an object.
pub(crate) struct SyncRegistration {
    /// The literal name of the component.
    pub name: SyntaxNode,
    /// `register` or `extend`.
    pub method: &'static str,
    /// The argument the configuration is passed as.
    pub argument: SyntaxNode,
    /// The configuration object: the argument, the object it wraps, or the
    /// value of the constant it names.
    pub configuration: SyntaxNode,
}

impl SyncRegistration {
    pub(crate) fn from_call(root: &SyntaxNode, call: &SyntaxNode) -> Option<Self> {
        let (method, index) = match jsquery::call_name(call)?.as_str() {
            "Component.register" | "Shopware.Component.register" => ("register", 1),
            "Component.extend" | "Shopware.Component.extend" => ("extend", 2),
            _ => return None,
        };
        let name = super::code_quality::literal_argument(call, 0)
            .filter(|name| !jsquery::string_value(name).is_empty())?;
        let argument = jsquery::argument_expression(call, index)?;
        let configuration = match argument.kind() {
            JS_OBJECT => argument.clone(),
            JS_CALL_EXPRESSION => wrapped_configuration(&argument)?,
            JS_IDENTIFIER => constant_configuration(root, &jsquery::identifier_text(&argument)?)?,
            _ => return None,
        };
        Some(Self {
            name,
            method,
            argument,
            configuration,
        })
    }
}

fn wrapped_configuration(call: &SyntaxNode) -> Option<SyntaxNode> {
    jsquery::call_name(call)?
        .ends_with("Component.wrapComponentConfig")
        .then(|| jsquery::object_argument(call, 0))
        .flatten()
}

/// The object a top-level `const name = { … }` holds.
fn constant_configuration(root: &SyntaxNode, name: &str) -> Option<SyntaxNode> {
    root.children()
        .filter(|node| node.kind() == JS_VARIABLE_DECLARATION)
        .find_map(|declaration| {
            let mut children = declaration.children();
            let binding = children.next()?;
            let value = children.next()?;
            // A TypeScript annotation is part of the binding.
            let bound = binding
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .find(|token| token.kind() == TK_IDENTIFIER)?;
            if binding.kind() != JS_IDENTIFIER || bound.text() != name {
                return None;
            }
            match value.kind() {
                JS_OBJECT => Some(value),
                JS_CALL_EXPRESSION => wrapped_configuration(&value),
                _ => None,
            }
        })
}

struct TwigImport {
    binding: String,
    size: u64,
}

/// The templates imported from files that exist.
fn twig_imports(root: &SyntaxNode, uri: &str) -> Vec<TwigImport> {
    let Ok(path) = swlsp_uriutil::path(uri) else {
        return Vec::new();
    };
    let directory = filepath::dir(&path);
    root.children()
        .filter(|node| node.kind() == JS_IMPORT_STATEMENT)
        .filter_map(|import| {
            let source = import.children().find(|child| child.kind() == JS_STRING)?;
            let target = jsquery::string_value(&source);
            if !target.starts_with('.') || !target.ends_with(".twig") {
                return None;
            }
            let binding = import
                .children_with_tokens()
                .filter_map(|element| element.into_token())
                .find(|token| token.kind() == TK_IDENTIFIER)?;
            let file = filepath::join(&[directory.as_str(), target.as_str()]);
            Some(TwigImport {
                binding: binding.text().to_owned(),
                size: std::fs::metadata(file).ok()?.len(),
            })
        })
        .collect()
}

pub(crate) fn mentions(node: &SyntaxNode, identifier: &str) -> bool {
    count_mentions(node, identifier) > 0
}

pub(crate) fn count_mentions(node: &SyntaxNode, identifier: &str) -> usize {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == TK_IDENTIFIER && token.text() == identifier)
        .count()
}

/// `Component.markComponentAsSync(name)`: the component is built on boot, so
/// its own chunk would be requested on every page load as well.
fn is_marked_sync(root: &SyntaxNode, name: &str) -> bool {
    jsquery::iter_calls(
        root,
        &[
            "Component.markComponentAsSync",
            "Shopware.Component.markComponentAsSync",
        ],
    )
    .any(|call| {
        jsquery::string_argument(&call, 0)
            .is_some_and(|argument| jsquery::string_value(&argument) == name)
    })
}
