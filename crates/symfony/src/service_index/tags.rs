//! Reverse lookup for service tags. Store candidates per source file so tag
//! queries can follow the current PHP hierarchy without reading every service.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};
use swlsp_php::PhpIndex;
use swlsp_store::Result;

use crate::tag_name::resolve_tag_name;

use super::{PathWrites, Service, ServiceIndex, ServicePrototype};

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct TagMembers {
    direct: Vec<String>,
    conditional: Vec<Conditional>,
    prototype: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Conditional {
    id: String,
    class: String,
    target: String,
}

type Tags = BTreeMap<String, TagMembers>;
pub(super) type TagWrites = BTreeMap<String, Tags>;

fn group_services<'a>(services: impl Iterator<Item = &'a Service>) -> Tags {
    let mut tags = Tags::new();
    for service in services {
        for name in service.tags.keys() {
            tags.entry(name.clone())
                .or_default()
                .direct
                .push(service.id.clone());
        }
        for (name, target) in &service.instanceof_tags {
            if !service.tags.contains_key(name) {
                tags.entry(name.clone())
                    .or_default()
                    .conditional
                    .push(Conditional {
                        id: service.id.clone(),
                        class: service.class.clone(),
                        target: target.clone(),
                    });
            }
        }
    }
    tags
}

/// Group the final per-ID definitions, after duplicate declarations in the
/// same file have been resolved. Include empty paths to remove old tags.
pub(super) fn prepare(
    services: &PathWrites<Service>,
    prototypes: &PathWrites<ServicePrototype>,
) -> TagWrites {
    let mut writes = TagWrites::new();
    for (path, items) in services {
        let tags = group_services(items.iter().map(|(_, service)| service));
        writes.insert(path.clone(), tags);
    }
    for (path, definitions) in prototypes {
        let tags = writes.entry(path.clone()).or_default();
        for (_, prototype) in definitions {
            for name in prototype
                .tags
                .keys()
                .chain(prototype.instanceof_tags.keys())
            {
                tags.entry(name.clone()).or_default().prototype = true;
            }
        }
    }
    writes
}

impl TagMembers {
    fn matching_ids<'a>(&'a self, php: Option<&'a PhpIndex>) -> impl Iterator<Item = &'a str> {
        self.direct
            .iter()
            .map(String::as_str)
            .chain(self.conditional.iter().filter_map(move |entry| {
                php?.is_subtype_of(&entry.class, &entry.target)
                    .then_some(entry.id.as_str())
            }))
    }
}

/// Index only the winning definitions of overlapping prototypes. This map
/// shares the expansion's lifetime, including its PHP revision.
#[derive(Default)]
pub(super) struct ExpandedPrototypes {
    pub(super) services: Arc<Vec<Service>>,
    tags: OnceLock<Tags>,
}

impl ExpandedPrototypes {
    pub(super) fn new(services: Vec<Service>) -> Self {
        Self {
            services: Arc::new(services),
            tags: OnceLock::new(),
        }
    }
}

impl ServiceIndex {
    /// All declared tag names, including conditional and prototype tags.
    pub fn get_all_tags(&self) -> Result<Vec<String>> {
        let php = self.php_index();
        let mut names: Vec<String> = self
            .tags
            .get_all_keys_view()?
            .iter()
            .filter_map(|tag| resolve_tag_name(tag, php.as_ref()))
            .collect();
        names.sort_unstable();
        names.dedup();
        Ok(names)
    }

    /// Service IDs with this tag, in bytewise order.
    pub fn get_services_by_tag(&self, tag_name: &str) -> Result<Vec<String>> {
        let php = self.php_index();
        let mut candidates = self.tags.get_values_view(tag_name)?.to_vec();
        for constant in self.tags.get_all_keys_view()?.iter() {
            if constant != tag_name
                && resolve_tag_name(constant, php.as_ref()).as_deref() == Some(tag_name)
            {
                candidates.extend(self.tags.get_values_view(constant)?.iter().cloned());
            }
        }
        let mut ids: Vec<_> = candidates
            .iter()
            .flat_map(|group| group.matching_ids(php.as_ref()))
            .map(str::to_owned)
            .collect();
        if candidates.iter().any(|group| group.prototype) && php.is_some() {
            let expanded = self.expanded_prototypes()?;
            let tags = expanded
                .tags
                .get_or_init(|| group_services(expanded.services.iter()));
            if let Some(group) = tags.get(tag_name) {
                // An explicit service shadows the generated ID even if it
                // doesn't have the tag. Only the keys are needed here.
                let explicit = self.services.get_all_keys_view()?;
                ids.extend(
                    group
                        .matching_ids(php.as_ref())
                        .filter(|id| {
                            explicit
                                .binary_search_by(|key| key.as_str().cmp(id))
                                .is_err()
                        })
                        .map(str::to_owned),
                );
            }
        }
        ids.sort_unstable();
        ids.dedup();
        Ok(ids)
    }
}

#[cfg(test)]
mod tests {
    use swlsp_store::{Indexer, ParsedFile};

    use super::*;

    #[test]
    fn tag_queries_expand_prototypes_only_for_tags_they_can_supply() {
        let cache = tempfile::tempdir().unwrap();
        let php = PhpIndex::open(cache.path(), None).unwrap();
        let index = ServiceIndex::new("/project", cache.path(), None).unwrap();
        index.set_php_index(Some(php.clone()));
        index
            .index(&ParsedFile::new(
                "/project/config/services.yaml",
                br"services:
  App\:
    resource: '../src/'
    tags: [generated]
  app.explicit:
    tags: [explicit]
"
                .to_vec(),
            ))
            .unwrap();
        assert_eq!(index.get_all_tags().unwrap(), ["explicit", "generated"]);
        assert!(index.get_services_by_tag("missing").unwrap().is_empty());
        assert_eq!(
            index.get_services_by_tag("explicit").unwrap(),
            ["app.explicit"]
        );
        assert!(index.prototype_cache.lock().unwrap().expanded.is_none());
        assert!(index.get_services_by_tag("generated").unwrap().is_empty());
        assert!(index.prototype_cache.lock().unwrap().expanded.is_some());
        index.close().unwrap();
        php.close().unwrap();
    }
}
