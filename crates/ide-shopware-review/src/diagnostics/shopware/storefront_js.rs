//! Storefront JavaScript rules of Shopware's `storefront-eslint-rules`:
//! imports of the plugin system, and the helpers Shopware 6.7 deprecates in
//! favour of the browser's own API (`DomAccess`, `HttpClient`, the
//! `query-string` package).

use std::sync::Arc;

use swlsp_js_rewrite::{
    default_import_binding, import_source, is_binding_unused, member_calls_on_binding,
    receiver_text, single_expression,
};
use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionSpec, Problem, RuleSpec, TextDocument};
use swlsp_parser_js::query as jsquery;
use swlsp_parser_js::syntax::{JS_IMPORT_STATEMENT, JS_STRING};
use swlsp_shopware::SupportedVersions;
use swlsp_syntax::{SyntaxElement, SyntaxNode, SyntaxNodeExt};
use swlsp_textutil::lowercase;
use swlsp_uriutil::filepath;

use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer, ProblemEditExt};

pub const STOREFRONT_PLUGIN_SYSTEM_IMPORT_CODE: &str = "storefront.plugin-system.import";
pub const STOREFRONT_DOM_ACCESS_CODE: &str = "storefront.dom-access.deprecated";
pub const STOREFRONT_HTTP_CLIENT_CODE: &str = "storefront.http-client.deprecated";
pub const STOREFRONT_QUERY_STRING_CODE: &str = "storefront.query-string.deprecated";

const UPGRADE_6_6_URL: &str = "https://github.com/shopware/shopware/blob/trunk/UPGRADE-6.6.md";
const UPGRADE_6_7_URL: &str = "https://github.com/shopware/shopware/blob/trunk/UPGRADE-6.7.md";

const STOREFRONT_RULES: &[RuleSpec] = &[
    RuleSpec::warning(
        STOREFRONT_PLUGIN_SYSTEM_IMPORT_CODE,
        "Use window.PluginManager and window.PluginBaseClass; a quick fix replaces the import.",
    )
    .exceptions(
        "Reported from Shopware 6.6 on. An import that does not bind a default name is \
         reported without a quick fix.",
    )
    .url(UPGRADE_6_6_URL),
    RuleSpec::warning(
        STOREFRONT_DOM_ACCESS_CODE,
        "Call the DOM API on the element: querySelector(), getAttribute(), dataset. A quick \
         fix rewrites the common calls; DomAccess throws for a missing element or \
         attribute where the DOM API returns null, so check each call. The import can be \
         removed by a quick fix once nothing uses it.",
    )
    .exceptions("Reported from Shopware 6.7 on, for the default import of the helper.")
    .url(UPGRADE_6_7_URL),
    RuleSpec::warning(
        STOREFRONT_HTTP_CLIENT_CODE,
        "Use fetch(): await the response and read it with text() or json().",
    )
    .exceptions("Reported from Shopware 6.7 on, at the import.")
    .url(UPGRADE_6_7_URL),
    RuleSpec::warning(
        STOREFRONT_QUERY_STRING_CODE,
        "Use URLSearchParams. A quick fix rewrites parse() and stringify() with one \
         argument; repeated keys become the last value and values stay strings, so check \
         each call.",
    )
    .exceptions("Reported from Shopware 6.7 on, for the default import of the package.")
    .url(UPGRADE_6_7_URL),
];

/// Every code of [`StorefrontJavaScriptAnalyzer`].
pub const STOREFRONT_JAVASCRIPT_CODES: &[&str] = &[
    STOREFRONT_PLUGIN_SYSTEM_IMPORT_CODE,
    STOREFRONT_DOM_ACCESS_CODE,
    STOREFRONT_HTTP_CLIENT_CODE,
    STOREFRONT_QUERY_STRING_CODE,
];

const PLUGIN_SYSTEM_GLOBALS: &[(&str, &str)] = &[
    ("src/plugin-system/plugin.manager", "window.PluginManager"),
    ("src/plugin-system/plugin.class", "window.PluginBaseClass"),
];
const DOM_ACCESS_MODULE: &str = "src/helper/dom-access.helper";
const HTTP_CLIENT_MODULE: &str = "src/service/http-client.service";
const QUERY_STRING_MODULE: &str = "query-string";

#[derive(Debug, Clone)]
pub struct StorefrontJavaScriptAnalyzer {
    versions: SupportedVersions,
}

impl StorefrontJavaScriptAnalyzer {
    pub fn new(versions: impl Into<SupportedVersions>) -> Self {
        Self {
            versions: versions.into(),
        }
    }
}

impl DeclaredAnalyzer for StorefrontJavaScriptAnalyzer {
    const INSPECTION: InspectionSpec = InspectionSpec::new(
        "shopware.storefront_javascript",
        "Storefront JavaScript importing the plugin system instead of using its globals, and from Shopware 6.7 the deprecated DomAccess and HttpClient helpers and the query-string package.",
        "shopware",
        &[LanguageId::JavaScript],
        "shopware-lsp",
    );
    const RULES: &'static [RuleSpec] = STOREFRONT_RULES;
}

impl ProblemAnalyzer for StorefrontJavaScriptAnalyzer {
    fn input_revision(&self, _document: &TextDocument) -> Option<u64> {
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
        // The Storefront bundle itself imports its own sources.
        if !document.uri.contains("Resources/app/storefront")
            || lowercase(&document.uri).contains("/storefront/resources/app/storefront/")
            || !matches!(
                lowercase(filepath::ext(&document.uri)).as_str(),
                ".js" | ".ts"
            )
        {
            return Ok(Vec::new());
        }
        // `window.PluginManager` is the one instance from Shopware 6.6 on,
        // so the code has to run there. Shopware 6.7 deprecates the helpers,
        // and what replaces them is the browser's own.
        let plugin_globals = self
            .versions
            .minimum_for_uri(&document.uri)
            .at_least(6, 6, 0);
        let deprecations = self.versions.installed().at_least(6, 7, 0);
        if !(plugin_globals || deprecations) {
            return Ok(Vec::new());
        }
        let mut result = Vec::new();
        for import in jsquery::nodes(&root, &[JS_IMPORT_STATEMENT]) {
            ctx.check()?;
            let Some(module) = import_source(&import) else {
                continue;
            };
            let binding = default_import_binding(&import);
            if plugin_globals
                && let Some((_, global)) = PLUGIN_SYSTEM_GLOBALS
                    .iter()
                    .find(|(path, _)| *path == module)
            {
                let mut found = problem(
                    STOREFRONT_PLUGIN_SYSTEM_IMPORT_CODE,
                    &import,
                    format!(
                        "Importing {module} bundles a second copy of the plugin system; use {global}"
                    ),
                );
                if let Some(binding) = &binding {
                    found = found.with_replace_node(
                        format!("Use {global}"),
                        &import,
                        format!("const {binding} = {global};"),
                        true,
                    );
                }
                result.push(found);
            }
            if !deprecations {
                continue;
            }
            match module.as_str() {
                DOM_ACCESS_MODULE => {
                    result.push(deprecated_import(
                        STOREFRONT_DOM_ACCESS_CODE,
                        &root,
                        &import,
                        binding.as_deref(),
                        "DomAccess is deprecated and removed in Shopware 6.8; use the DOM API of the browser",
                    ));
                    if let Some(binding) = &binding {
                        dom_access_calls(&root, binding, &mut result);
                    }
                }
                QUERY_STRING_MODULE => {
                    result.push(deprecated_import(
                        STOREFRONT_QUERY_STRING_CODE,
                        &root,
                        &import,
                        binding.as_deref(),
                        "The query-string package is no longer part of the Storefront; use URLSearchParams",
                    ));
                    if let Some(binding) = &binding {
                        query_string_calls(&root, binding, &mut result);
                    }
                }
                HTTP_CLIENT_MODULE => result.push(problem(
                    STOREFRONT_HTTP_CLIENT_CODE,
                    &import,
                    "HttpClient is deprecated and removed in Shopware 6.8; use fetch()".to_owned(),
                )),
                _ => {}
            }
        }
        Ok(result)
    }
}

fn problem(code: &str, node: &SyntaxNode, message: String) -> Problem {
    Problem::new(code, node.range_trimmed_trivia(), message)
        .with_element(SyntaxElement::Node(node.clone()))
}

fn trimmed(node: &SyntaxNode) -> String {
    node.text().to_string().trim().to_owned()
}

/// The import of a deprecated helper. It can be removed once nothing in the
/// file uses its binding any more.
fn deprecated_import(
    code: &str,
    root: &SyntaxNode,
    import: &SyntaxNode,
    binding: Option<&str>,
    message: &str,
) -> Problem {
    let mut found = problem(code, import, message.to_owned());
    if binding.is_some_and(|binding| is_binding_unused(root, binding)) {
        found = found.with_delete_node_line("Remove the unused import", import);
    }
    found
}

fn dom_access_calls(root: &SyntaxNode, binding: &str, result: &mut Vec<Problem>) {
    for (call, method) in member_calls_on_binding(root, binding) {
        let mut found = problem(
            STOREFRONT_DOM_ACCESS_CODE,
            &call,
            format!(
                "DomAccess.{method}() is deprecated and removed in Shopware 6.8; use the DOM API of the browser"
            ),
        );
        let arguments: Vec<SyntaxNode> = jsquery::iter_arguments(&call).collect();
        // The helpers throw for a missing element or attribute unless their
        // third argument says otherwise; the DOM API returns null.
        let replacement = match (method.as_str(), arguments.as_slice()) {
            (
                "querySelector" | "querySelectorAll" | "hasAttribute" | "getAttribute",
                [element, name, ..],
            ) => Some(format!(
                "{}.{method}({})",
                receiver_text(element),
                trimmed(name)
            )),
            ("getDataAttribute", [element, name, ..]) => single_expression(name)
                .filter(|name| name.kind() == JS_STRING)
                .and_then(|name| dataset_key(&jsquery::string_value(&name)))
                .map(|key| format!("{}.dataset.{key}", receiver_text(element))),
            _ => None,
        };
        if let Some(replacement) = replacement {
            found = found.with_replace_node(
                "Use the DOM API (returns null where DomAccess throws)",
                &call,
                replacement,
                false,
            );
        }
        result.push(found);
    }
}

/// `data-foo-bar` as the `dataset` property `fooBar`.
fn dataset_key(attribute: &str) -> Option<String> {
    let name = attribute.strip_prefix("data-")?;
    if name.is_empty()
        || !name.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
        })
        || name.starts_with(|character: char| character.is_ascii_digit() || character == '-')
    {
        return None;
    }
    let mut key = String::new();
    let mut upper = false;
    for character in name.chars() {
        if character == '-' {
            upper = true;
        } else if upper {
            key.push(character.to_ascii_uppercase());
            upper = false;
        } else {
            key.push(character);
        }
    }
    Some(key)
}

fn query_string_calls(root: &SyntaxNode, binding: &str, result: &mut Vec<Problem>) {
    for (call, method) in member_calls_on_binding(root, binding) {
        let argument = jsquery::iter_arguments(&call)
            .next()
            .map(|argument| trimmed(&argument));
        let single = jsquery::iter_arguments(&call).count() == 1;
        let replacement = match (method.as_str(), argument) {
            ("parse", Some(argument)) if single => Some(format!(
                "Object.fromEntries(new URLSearchParams({argument}).entries())"
            )),
            ("stringify", Some(argument)) if single => {
                Some(format!("new URLSearchParams({argument}).toString()"))
            }
            _ => None,
        };
        let mut found = problem(
            STOREFRONT_QUERY_STRING_CODE,
            &call,
            format!(
                "query-string {method}() is no longer available in the Storefront; use URLSearchParams"
            ),
        );
        if let Some(replacement) = replacement {
            found = found.with_replace_node(
                "Use URLSearchParams (repeated keys and value types differ)",
                &call,
                replacement,
                false,
            );
        }
        result.push(found);
    }
}
