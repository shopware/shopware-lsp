//! Static constructor injections, looked up by class even when the service ID
//! differs from it. Keep conflicting registrations for the caller to resolve.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use swlsp_syntax::{LineIndex, SyntaxNode};

use crate::{
    ServiceArgumentReference, ServiceIndex, php_service_argument_references,
    xml_service_argument_references, yaml_service_argument_references,
};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Binding {
    name: String,
    index: i32,
    service: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConstructorBindings {
    pub path: String,
    bindings: Vec<Binding>,
}

impl ConstructorBindings {
    /// All static service IDs injected at this position or named parameter.
    pub fn services(&self, index: usize, parameter: &str) -> impl Iterator<Item = &str> {
        self.bindings
            .iter()
            .filter(move |b| {
                if b.name.is_empty() {
                    usize::try_from(b.index) == Ok(index)
                } else {
                    b.name.trim_start_matches('$') == parameter.trim_start_matches('$')
                }
            })
            .map(|b| b.service.as_str())
    }

    pub(crate) fn collect(
        path: &str,
        references: Vec<ServiceArgumentReference>,
    ) -> BTreeMap<String, Self> {
        let mut result = BTreeMap::new();
        for reference in references {
            if !reference.method_name.is_empty()
                || reference.owner_class.is_empty()
                || reference.service_id.is_empty()
                || (reference.parameter_name.is_empty() && reference.parameter_index < 0)
            {
                continue;
            }
            let class = class_key(&reference.owner_class);
            let record = result.entry(class).or_insert_with(|| Self {
                path: path.to_owned(),
                bindings: Vec::new(),
            });
            record.bindings.push(Binding {
                name: reference.parameter_name,
                index: reference.parameter_index,
                service: reference.service_id,
            });
        }
        for record in result.values_mut() {
            record.bindings.sort();
            record.bindings.dedup();
        }
        result
    }

    /// Extract replacements from an unsaved service configuration. An empty
    /// map also shadows any bindings removed from the file in the editor.
    pub fn in_document(path: &str, root: &SyntaxNode, lines: &LineIndex) -> BTreeMap<String, Self> {
        let extension = path
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase());
        let references = match extension.as_deref() {
            Some("php")
                if crate::service_index::is_php_service_config_candidate(lines.source()) =>
            {
                php_service_argument_references(path, root, lines)
            }
            Some("xml") => xml_service_argument_references(root),
            Some("yaml" | "yml") => yaml_service_argument_references(root),
            _ => Vec::new(),
        };
        Self::collect(path, references)
    }
}

fn class_key(class: &str) -> String {
    class.trim_start_matches('\\').to_ascii_lowercase()
}

impl ServiceIndex {
    /// One record per configuration file for this exact PHP class.
    pub fn constructor_bindings(
        &self,
        class: &str,
    ) -> swlsp_indexer::Result<Vec<ConstructorBindings>> {
        self.bindings.get_values(&class_key(class))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swlsp_indexer::{Indexer, ParsedFile};

    #[test]
    fn constructor_bindings_follow_their_source_file() {
        let cache = tempfile::tempdir().unwrap();
        let index = ServiceIndex::new("/project", cache.path(), None).unwrap();
        let files = [
            (
                "/project/services.xml",
                r#"<container><services><service id="example" class="App\Reader">
                <argument type="service" id="first"/>
                <argument type="service" key="$items" id="product.repository"/>
                <call method="other"><argument type="service" id="ignored"/></call>
            </service></services></container>"#,
            ),
            (
                "/project/services.yaml",
                "services:\n  App\\Reader:\n    arguments:\n      $items: '@order.repository'\n",
            ),
            (
                "/project/services.php",
                r"<?php
use Symfony\Component\DependencyInjection\Loader\Configurator\ContainerConfigurator;
use function Symfony\Component\DependencyInjection\Loader\Configurator\service;
use App\Reader;
return static function (ContainerConfigurator $container): void {
    $services = $container->services();
    $services->set(Reader::class)->args([null, service('category.repository')]);
};",
            ),
        ];
        for (path, source) in files {
            index.index(&ParsedFile::from_source(path, source)).unwrap();
        }
        index.close().unwrap();
        let index = ServiceIndex::new("/project", cache.path(), None).unwrap();
        let services = |pos, name: &str| {
            let mut result = Vec::new();
            for binding in index.constructor_bindings(r"\App\Reader").unwrap() {
                result.extend(binding.services(pos, name).map(str::to_owned));
            }
            result.sort();
            result
        };
        assert_eq!(
            services(1, "$items"),
            [
                "category.repository",
                "order.repository",
                "product.repository"
            ]
        );
        assert_eq!(services(0, "$other"), ["first"]);
        index.removed_files(&[files[0].0.to_owned()]).unwrap();
        index
            .index(&ParsedFile::from_source(files[2].0, "<?php"))
            .unwrap();
        assert_eq!(services(1, "items"), ["order.repository"]);
        index.clear().unwrap();
        assert!(services(1, "items").is_empty());
        index.close().unwrap();
    }
}
