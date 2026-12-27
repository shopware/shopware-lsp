//! One immutable view for name lookup, completion and diagnostics. Keep the
//! existing declaration order when PHP and anonymous components share a name.

use super::*;

#[derive(Default)]
pub struct ComponentCatalog {
    components: Vec<Component>,
    names: Vec<String>,
    by_name: HashMap<String, Vec<usize>>,
}

impl ComponentCatalog {
    pub(super) fn new(components: Vec<Component>) -> Self {
        let mut names = Vec::new();
        let mut by_name = HashMap::<String, Vec<usize>>::new();
        // build_components sorts by folded name, then declaration location.
        for (i, component) in components.iter().enumerate() {
            let indices = by_name.entry(component.name.clone()).or_insert_with(|| {
                names.push(component.name.clone());
                Vec::new()
            });
            indices.push(i);
        }
        Self {
            components,
            names,
            by_name,
        }
    }

    pub fn components(&self) -> &[Component] {
        &self.components
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    pub fn contains(&self, name: &str) -> bool {
        self.by_name.contains_key(name)
    }

    pub fn find(&self, name: &str) -> impl Iterator<Item = &Component> {
        self.by_name
            .get(name)
            .into_iter()
            .flatten()
            .filter_map(|&i| self.components.get(i))
    }
}

/// Reverse lookups run for ordinary Twig variables too. Explicit templates
/// may be anywhere. Implicit service templates always use the matched
/// namespace's directory, so we can exclude unrelated files before expanding
/// Symfony service prototypes or enumerating anonymous templates.
pub(super) struct TemplateCandidates {
    explicit: HashSet<String>,
    directories: Vec<String>,
    anonymous: Vec<String>,
}

impl TemplateCandidates {
    fn contains(&self, name: &str) -> bool {
        self.explicit.contains(name)
            || self.directories.iter().any(|dir| name.starts_with(dir))
            || anonymous_component_name(name, &self.anonymous).is_some()
    }
}

impl Index {
    // A template can introduce an anonymous component even without a
    // component record. Edits to callers never change template paths.
    fn catalog_revision(&self) -> u64 {
        let deps = read(&self.dependencies);
        self.records.revision()
            + deps.php.revision()
            + deps
                .services
                .as_deref()
                .map_or(0, ServiceProvider::revision)
            + deps
                .twig
                .as_deref()
                .map_or(0, TemplateProvider::template_catalog_revision)
    }

    pub(super) fn may_implement_component(&self, names: &HashSet<String>) -> Result<bool> {
        let revision = self.catalog_revision();
        let matches =
            |candidates: &TemplateCandidates| names.iter().any(|name| candidates.contains(name));
        let epoch = {
            let catalog = lock(&self.catalog);
            if catalog.revision == revision && catalog.view.is_some() {
                return Ok(true);
            }
            if let Some((cached, candidates)) = &catalog.templates
                && *cached == revision
            {
                let candidates = candidates.clone();
                drop(catalog);
                return Ok(matches(&candidates));
            }
            catalog.epoch
        };
        let records = self.records.get_all_values_view()?;
        let compiled = self.compiled_components();
        let candidates = Arc::new(TemplateCandidates {
            explicit: records
                .iter()
                .flat_map(|record| &record.declarations)
                .chain(&compiled)
                .filter(|declaration| !declaration.template.is_empty())
                .map(|declaration| normalize_template(&declaration.template))
                .collect(),
            directories: std::iter::once("components/".to_owned())
                .chain(
                    self.namespaces(&records)?
                        .iter()
                        .map(|ns| normalize_directory(&ns.template_directory)),
                )
                .collect(),
            anonymous: anonymous_directories(&records),
        });
        let result = matches(&candidates);
        let mut catalog = lock(&self.catalog);
        if catalog.epoch == epoch {
            catalog.templates = Some((revision, candidates));
        }
        Ok(result)
    }

    /// Check the revision before materializing compiled declarations. Never
    /// hold the catalog lock while resolving dependencies or reading SQLite.
    pub fn catalog_view(&self) -> Result<Arc<ComponentCatalog>> {
        let revision = self.catalog_revision();
        let epoch = {
            let catalog = lock(&self.catalog);
            if catalog.revision == revision
                && let Some(view) = &catalog.view
            {
                return Ok(view.clone());
            }
            catalog.epoch
        };
        let result = Arc::new(ComponentCatalog::new(self.build_components()?));
        let mut catalog = lock(&self.catalog);
        if catalog.epoch == epoch {
            catalog.invalidate();
            catalog.revision = revision;
            catalog.view = Some(result.clone());
        } else if catalog.revision == revision
            && let Some(view) = &catalog.view
        {
            // Another reader published this generation while we built it.
            return Ok(view.clone());
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_completion_defers_the_catalog_until_the_template_becomes_a_component() {
        let dir = tempfile::tempdir().unwrap();
        let index = Index::new(dir.path(), None).unwrap();
        let path = "/app/templates/storefront/component/item.html.twig";
        for _ in 0..2 {
            assert!(index.components_for_template(path).unwrap().is_empty());
            assert!(lock(&index.catalog).view.is_none());
        }
        let php = br"<?php namespace App\Twig\Components;
            #[\Symfony\UX\TwigComponent\Attribute\AsTwigComponent(template: 'storefront/component/item.html.twig')]
            class Item {}";
        index
            .index(&ParsedFile::new("/app/src/Item.php", php.to_vec()))
            .unwrap();
        let components = index.components_for_template(path).unwrap();
        assert_eq!(components.len(), 1);
        assert_eq!(components[0].name, "Item");
        index.close().unwrap();
    }
}
