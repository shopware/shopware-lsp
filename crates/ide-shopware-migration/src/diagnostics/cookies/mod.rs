//! Cookie provider decorators.
//!
//! `CookieProviderInterface` is deprecated since Shopware 6.7.3, which
//! dispatches `CookieGroupCollectEvent` instead. The decorators all edit one
//! nested array, in a handful of shapes. [`provider`] reads such a method
//! into the cookies it adds and the conditions around them, and [`render`]
//! writes the listener that adds the same cookies. Code outside those shapes
//! is reported without a quick fix.

mod arrays;
mod conditions;
mod provider;
mod render;

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use swlsp_ide::diagnostics::PathFilter;
use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionSpec, Problem, RuleSpec, TextDocument};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::PHP_CLASS_DECLARATION;
use swlsp_php::NameResolver;
use swlsp_shopware::SupportedVersions;
use swlsp_symfony::{Service, ServiceIndex};
use swlsp_syntax::SyntaxNode;
use swlsp_textutil::eq_ignore_case;

use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer, class_name_range, inputs};

pub(crate) use provider::Provider;
pub(crate) use render::rewrite_provider;

pub(crate) const COOKIE_PROVIDER_INTERFACE: &str =
    "Shopware\\Storefront\\Framework\\Cookie\\CookieProviderInterface";
const COOKIE_EVENT: &str = "Shopware\\Core\\Content\\Cookie\\Event\\CookieGroupCollectEvent";
const CORE_NAMESPACE: &str = "Shopware\\Storefront\\Framework\\Cookie";
const AS_DECORATOR: &str = "Symfony\\Component\\DependencyInjection\\Attribute\\AsDecorator";

const COOKIE_PROVIDER_RULE: RuleSpec = RuleSpec::warning(
    "shopware.migration.cookie_provider.event",
    "Add the cookies in a listener of CookieGroupCollectEvent instead of decorating \
     CookieProviderInterface. A quick fix turns the class into that listener and registers it \
     in place of the decorator, in XML, YAML and PHP service files or with #[AsEventListener]. \
     Code that calls getCookieGroups() on the class, such as its unit test, has to be adapted \
     by hand.",
)
.exceptions(
    "The event exists since Shopware 6.7.3. An extension that also supports 6.7.0 to 6.7.2 gets \
     a hint, as it has to raise its shopware/core constraint first, and one that supports 6.6 or \
     older is not reported. Decorators that do more than add cookies in a recognized way, such \
     as removing or renaming groups, are reported without a quick fix.",
);

/// What the fix needs besides the class: the service files that register it
/// as a decorator, and whether the extension still supports a Shopware
/// version without the event.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CookieProviderPayload {
    pub convertible: bool,
    pub raises_version: bool,
    pub service_files: Vec<String>,
}

pub struct CookieProviderAnalyzer {
    services: Arc<ServiceIndex>,
    versions: SupportedVersions,
}

impl CookieProviderAnalyzer {
    pub fn new(services: Arc<ServiceIndex>, versions: impl Into<SupportedVersions>) -> Self {
        Self {
            services,
            versions: versions.into(),
        }
    }

    /// The files that register `class_name` as a decorator of the provider,
    /// and whether Symfony reads the listener attribute of the class.
    fn registrations(&self, class_name: &str) -> Result<(Vec<String>, bool), BoxError> {
        let mut files = Vec::new();
        let mut services = 0;
        let mut autoconfigured = 0;
        for service in self.services.service_definitions()? {
            if !eq_ignore_case(service_class(&service), class_name) {
                continue;
            }
            services += 1;
            autoconfigured += usize::from(service.autoconfigure);
            if is_cookie_decorator(&service, class_name) {
                files.push(service.path);
            }
        }
        files.sort_unstable();
        files.dedup();
        Ok((files, services > 0 && services == autoconfigured))
    }
}

fn service_class(service: &Service) -> &str {
    let class = if service.class.is_empty() {
        &service.id
    } else {
        &service.class
    };
    class.trim_matches('\\')
}

/// Whether `service` registers `class_name` as a decorator of the provider.
pub(crate) fn is_cookie_decorator(service: &Service, class_name: &str) -> bool {
    eq_ignore_case(
        service.decorates.trim_matches('\\'),
        COOKIE_PROVIDER_INTERFACE,
    ) && eq_ignore_case(service_class(service), class_name)
}

impl DeclaredAnalyzer for CookieProviderAnalyzer {
    const INSPECTION: InspectionSpec = InspectionSpec::new(
        "shopware.migration.cookie_provider",
        "Decorators of the deprecated CookieProviderInterface, which a listener of CookieGroupCollectEvent replaces.",
        "shopware.migrations",
        &[LanguageId::Php],
        "shopware-lsp",
    );
    const RULES: &'static [RuleSpec] = &[COOKIE_PROVIDER_RULE];
}

impl ProblemAnalyzer for CookieProviderAnalyzer {
    fn input_revision(&self, _document: &TextDocument) -> Option<u64> {
        // Services registered by directory depend on the PHP classes in it.
        Some(inputs(&self.services) + inputs(&self.services.php_index()))
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        let filter = PathFilter::all()
            .exclude_tests()
            .exclude_vendor()
            .extensions(&[".php"]);
        if !document.source().contains("CookieProviderInterface") || !filter.matches(&document.uri)
        {
            return Ok(Vec::new());
        }
        let version = self.versions.minimum_for_uri(&document.uri);
        if !version.at_least(6, 7, 0) {
            return Ok(Vec::new());
        }
        let raises_version = !version.at_least(6, 7, 3);
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        let resolver = NameResolver::new(&root);
        let namespace = phpquery::namespace(&root);
        if eq_ignore_case(&namespace, CORE_NAMESPACE) {
            return Ok(Vec::new());
        }
        let mut problems = Vec::new();
        for class in phpquery::classes(&root) {
            ctx.check()?;
            if class.kind() != PHP_CLASS_DECLARATION || !implements_provider(&class, &resolver) {
                continue;
            }
            let class_name = qualified_class_name(&root, &class);
            let (service_files, autoconfigured) = self.registrations(&class_name)?;
            let convertible = Provider::read(&class, &resolver).is_some_and(|provider| {
                // The registration is either an attribute or a service file.
                if provider.decorator_attribute().is_some() {
                    service_files.is_empty() && autoconfigured
                } else {
                    !service_files.is_empty()
                }
            });
            let message = if raises_version {
                "CookieProviderInterface is deprecated: once this extension requires Shopware 6.7.3, add the cookies in a CookieGroupCollectEvent listener"
            } else {
                "CookieProviderInterface is deprecated: add the cookies in a CookieGroupCollectEvent listener"
            };
            let mut problem =
                Problem::from_rule(&COOKIE_PROVIDER_RULE, class_name_range(&class), message)
                    .with_element(class.clone())
                    .with_payload(&CookieProviderPayload {
                        convertible,
                        raises_version,
                        service_files,
                    })?;
            if raises_version {
                problem = problem.with_severity(DiagnosticSeverity::HINT);
            }
            problems.push(problem);
        }
        Ok(problems)
    }
}

pub(crate) fn qualified_class_name(root: &SyntaxNode, class: &SyntaxNode) -> String {
    let namespace = phpquery::namespace(root);
    let name = phpquery::class_name(class);
    if namespace.is_empty() {
        name
    } else {
        format!("{namespace}\\{name}")
    }
}

fn implements_provider(class: &SyntaxNode, resolver: &NameResolver) -> bool {
    phpquery::class_implements(class)
        .iter()
        .any(|name| is_class(resolver, name, COOKIE_PROVIDER_INTERFACE))
}

fn is_class(resolver: &NameResolver, name: &str, class: &str) -> bool {
    eq_ignore_case(resolver.resolve(name).trim_matches('\\'), class)
}
