//! Symfony analytics catalogs:
//! routes, services, Twig extensions, template usages and variables, Twig
//! components, and the local Symfony profiler request index.
//!
//! Every catalog is exposed as a custom LSP command with a JSON response.

pub mod profiler;
mod profiler_serialized;
pub mod route_catalog;
mod service_locator;

pub use profiler::{
    LIST_PROFILER_REQUESTS_COMMAND, ProfilerCatalogProvider, ProfilerMailMessage,
    ProfilerRequestCatalogEntry, ProfilerRequestCatalogRequest, ProfilerRuntimeTwigComponent,
};
pub use route_catalog::{
    LIST_ROUTES_COMMAND, RouteCatalogEntry, RouteCatalogProvider, RouteCatalogRequest,
};
pub use service_locator::{
    LOCATE_SERVICES_COMMAND, ServiceDefinitionSourceEntry, ServiceLocatorEntry,
    ServiceLocatorProvider, ServiceLocatorRequest,
};
// What the analytics providers of all domains share.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::analytics::*;

/// Statically rendered templates per controller method, loaded per PHP file.
pub struct RouteTemplateResolver<'a> {
    php: Option<&'a swlsp_php::PhpIndex>,
    twig: Option<&'a swlsp_twig::TwigIndexer>,
    by_path: std::collections::HashMap<String, std::collections::HashMap<String, Vec<String>>>,
}

impl<'a> RouteTemplateResolver<'a> {
    pub fn new(
        php: Option<&'a swlsp_php::PhpIndex>,
        twig: Option<&'a swlsp_twig::TwigIndexer>,
    ) -> Self {
        Self {
            php,
            twig,
            by_path: std::collections::HashMap::new(),
        }
    }

    pub fn for_method(&mut self, method: &swlsp_php_semantic::Symbol) -> Result<Vec<String>> {
        let (Some(php), Some(twig)) = (self.php, self.twig) else {
            return Ok(Vec::new());
        };
        if method.path.is_empty() {
            return Ok(Vec::new());
        }
        if !self.by_path.contains_key(method.path.as_str()) {
            let loaded = load_route_templates(php, twig, method.path.as_str())?;
            self.by_path.insert(method.path.to_string(), loaded);
        }
        Ok(self.by_path[method.path.as_str()]
            .get(&swlsp_textutil::lowercase(&method.fully_qualified))
            .cloned()
            .unwrap_or_default())
    }
}

pub fn load_route_templates(
    php: &swlsp_php::PhpIndex,
    twig: &swlsp_twig::TwigIndexer,
    path: &str,
) -> Result<std::collections::HashMap<String, Vec<String>>> {
    let references = twig.get_template_references_by_path(path)?;
    let symbols = php.semantic_snapshot().symbols_in(path);
    let mut values: std::collections::HashMap<String, std::collections::BTreeSet<String>> =
        std::collections::HashMap::new();
    for reference in references {
        if !matches!(
            reference.kind,
            swlsp_twig::TemplateReferenceKind::Render
                | swlsp_twig::TemplateReferenceKind::Attribute
        ) {
            continue;
        }
        let Some(method) = enclosing_template_method(&symbols, reference.range) else {
            continue;
        };
        values
            .entry(swlsp_textutil::lowercase(&method.fully_qualified))
            .or_default()
            .insert(reference.template);
    }
    Ok(values
        .into_iter()
        .map(|(method, templates)| (method, templates.into_iter().collect()))
        .collect())
}

#[cfg(test)]
mod tests;
