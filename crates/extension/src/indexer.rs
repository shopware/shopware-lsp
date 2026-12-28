use std::path::Path;
use std::sync::{Arc, RwLock};

use swlsp_php::PhpIndex;
use swlsp_php_binder::Binder;
use swlsp_php_semantic::Document;
use swlsp_store::{
    DataIndexer, Error, Indexer, Mutation, ParsedFile, Prepared, PreparingIndexer, Result, Store,
    TransactionalClearer, TransactionalRemover,
};
use swlsp_uriutil::filepath;

use crate::CustomEntity;
use crate::bundle::{create_bundle_from_class, is_shopware_bundle, is_valid_for_index};
use crate::manifest::parse_manifest_tree;
use crate::types::{ShopwareExtension, ShopwareExtensionType};
use swlsp_uriutil::filepath::dir;

/// Indexes Shopware plugin/bundle classes and app manifests, keyed by
/// extension name.
pub struct ExtensionIndexer {
    repository: DataIndexer<ShopwareExtension>,
    custom_entities: DataIndexer<CustomEntity>,
    php_index: RwLock<Option<PhpIndex>>,
}

enum PreparedExtensions {
    Extensions(Vec<ShopwareExtension>),
    CustomEntities(Vec<CustomEntity>),
}

impl ExtensionIndexer {
    pub fn new(config_dir: impl AsRef<Path>, store: Option<&Store>) -> Result<Self> {
        let repository = DataIndexer::repository(
            config_dir.as_ref().join("extension.db"),
            "extensions",
            store,
        )?;
        let custom_entities = DataIndexer::repository(
            config_dir.as_ref().join("app_custom_entities.db"),
            "extensions.custom_entities",
            store,
        )?;
        Ok(Self {
            custom_entities,
            repository,
            php_index: RwLock::new(None),
        })
    }

    /// Reuses the PHP index's memoized analysis of each prepared file instead
    /// of binding PHP files a second time.
    pub fn set_php_index(&self, php_index: Option<PhpIndex>) {
        *self
            .php_index
            .write()
            .unwrap_or_else(|error| error.into_inner()) = php_index;
    }

    fn prepare_extensions(&self, file: &ParsedFile) -> Option<Vec<ShopwareExtension>> {
        if !is_valid_for_index(file.path()) {
            return None;
        }
        match file.extension() {
            ".php" => Some(self.prepare_bundle(file)),
            ".xml" => prepare_app(file),
            _ => None,
        }
    }

    fn prepare_bundle(&self, file: &ParsedFile) -> Vec<ShopwareExtension> {
        let php_index = self
            .php_index
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        let document: Arc<Document> = match (php_index, file.syntax_tree()) {
            (Some(php_index), _) => php_index.analyze_parsed_file(file),
            (None, Some(tree)) => Arc::new(Binder::new().bind(file.path(), 0, tree)),
            (None, None) => return Vec::new(),
        };
        document
            .symbols
            .iter()
            .find(|symbol| is_shopware_bundle(symbol))
            .map(create_bundle_from_class)
            .into_iter()
            .collect()
    }

    /// Entity declarations granted implicitly by one specific app's Resources/entities.xml.
    pub fn custom_entities(&self, path: &str) -> Result<Arc<[CustomEntity]>> {
        self.custom_entities.get_values_by_path_view(path)
    }

    pub fn app_revision(&self) -> u64 {
        self.repository
            .revision()
            .wrapping_add(self.custom_entities.revision())
    }

    /// The app whose root contains `path` most specifically.
    pub fn find_app_for_file(&self, path: &str) -> Result<Option<ShopwareExtension>> {
        self.find_for_file(path, |extension| {
            extension.kind == ShopwareExtensionType::App
        })
    }

    /// The bundle or app whose root contains `path` most specifically.
    pub fn find_extension_for_file(&self, path: &str) -> Result<Option<ShopwareExtension>> {
        self.find_for_file(path, |_| true)
    }

    fn find_for_file(
        &self,
        path: &str,
        accepts: impl Fn(&ShopwareExtension) -> bool,
    ) -> Result<Option<ShopwareExtension>> {
        let extensions = self.get_all()?;
        let path = filepath::clean(path);
        let mut best: Option<(usize, &ShopwareExtension)> = None;
        for current in extensions.iter().filter(|extension| accepts(extension)) {
            let root = filepath::clean(&current.root_path());
            if filepath::rel_within(&root, &path).is_some()
                && best.is_none_or(|(length, _)| root.len() > length)
            {
                best = Some((root.len(), current));
            }
        }
        Ok(best.map(|(_, extension)| extension.clone()))
    }

    pub fn find_by_name(&self, name: &str) -> Result<Option<ShopwareExtension>> {
        Ok(self.repository.get_values_view(name)?.first().cloned())
    }

    pub fn get_extension_by_name(&self, name: &str) -> Option<ShopwareExtension> {
        self.find_by_name(name).ok().flatten()
    }

    pub fn get_all(&self) -> Result<Arc<[ShopwareExtension]>> {
        self.repository.get_all_values_view()
    }

    /// The underlying repository (for diagnostics and tests).
    pub fn repository(&self) -> &DataIndexer<ShopwareExtension> {
        &self.repository
    }
}

fn prepare_app(file: &ParsedFile) -> Option<Vec<ShopwareExtension>> {
    let path = file.path();
    if filepath::base(path) != "manifest.xml" {
        return None;
    }
    let manifest = file
        .syntax_tree()
        .and_then(|tree| parse_manifest_tree(path, tree));
    Some(
        manifest
            .map(|manifest| ShopwareExtension {
                name: manifest.name,
                kind: ShopwareExtensionType::App,
                path: dir(path),
                permissions: manifest.permissions,
            })
            .into_iter()
            .collect(),
    )
}

impl Indexer for ExtensionIndexer {
    fn id(&self) -> &str {
        "extension.indexer"
    }

    fn index(&self, file: &ParsedFile) -> Result<()> {
        let prepared = self.prepare(file)?;
        self.index_prepared(file, prepared.as_ref())
    }

    fn removed_files(&self, paths: &[String]) -> Result<()> {
        self.repository.batch_delete_by_file_paths(paths)?;
        self.custom_entities.batch_delete_by_file_paths(paths)
    }

    fn close(&self) -> Result<()> {
        self.repository.close().and(self.custom_entities.close())
    }

    fn clear(&self) -> Result<()> {
        self.repository.clear()?;
        self.custom_entities.clear()
    }

    fn as_preparing(&self) -> Option<&dyn PreparingIndexer> {
        Some(self)
    }

    fn as_transactional_remover(&self) -> Option<&dyn TransactionalRemover> {
        Some(self)
    }

    fn as_transactional_clearer(&self) -> Option<&dyn TransactionalClearer> {
        Some(self)
    }
}

impl PreparingIndexer for ExtensionIndexer {
    fn prepare(&self, file: &ParsedFile) -> Result<Option<Prepared>> {
        let prepared = if file.path().ends_with("entities.xml")
            && filepath::to_slash_cow(file.path()).ends_with("/Resources/entities.xml")
            && is_valid_for_index(file.path())
        {
            Some(PreparedExtensions::CustomEntities(
                file.syntax_tree()
                    .map(crate::custom_entities)
                    .unwrap_or_default(),
            ))
        } else {
            self.prepare_extensions(file)
                .map(PreparedExtensions::Extensions)
        };
        Ok(prepared.map(|data| Box::new(data) as Prepared))
    }

    fn index_prepared(&self, file: &ParsedFile, prepared: Option<&Prepared>) -> Result<()> {
        let Some(prepared) = prepared else {
            return Ok(());
        };
        let Some(data) = prepared.downcast_ref::<PreparedExtensions>() else {
            return Err(Error::msg(format!(
                "prepared extensions are required for {}",
                file.path()
            )));
        };
        match data {
            PreparedExtensions::Extensions(extensions) => self.repository.batch_save_items_in(
                file.mutation(),
                [(
                    file.path(),
                    extensions
                        .iter()
                        .map(|extension| (extension.name.as_str(), extension)),
                )],
            ),
            PreparedExtensions::CustomEntities(entities) => {
                self.custom_entities.batch_save_items_in(
                    file.mutation(),
                    [(
                        file.path(),
                        entities
                            .iter()
                            .map(|entity| (entity.name.value.as_str(), entity)),
                    )],
                )
            }
        }
    }
}

impl TransactionalRemover for ExtensionIndexer {
    fn removed_files_in(&self, paths: &[String], mutation: &Mutation) -> Result<()> {
        self.repository
            .batch_delete_by_file_paths_in(Some(mutation), paths)?;
        self.custom_entities
            .batch_delete_by_file_paths_in(Some(mutation), paths)
    }
}

impl TransactionalClearer for ExtensionIndexer {
    fn clear_in(&self, mutation: &Mutation) -> Result<()> {
        self.repository.clear_in(Some(mutation))?;
        self.custom_entities.clear_in(Some(mutation))
    }
}

/// Advanced by every committed change to the indexed extensions and by the
/// PHP index their classes resolve through.
impl swlsp_store::Revisioned for ExtensionIndexer {
    fn revision(&self) -> u64 {
        let php = self
            .php_index
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        self.app_revision()
            .wrapping_add(swlsp_store::Revisioned::revision(&php))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_entities_follow_their_source_and_survive_restart() {
        let cache = tempfile::tempdir().unwrap();
        let path = filepath::from_slash("/custom/apps/Demo/Resources/entities.xml");
        let other = filepath::from_slash("/custom/apps/Other/Resources/entities.xml");
        let update = |index: &ExtensionIndexer, name: &str| {
            let source = format!(
                r#"<entities><entity name="{name}"><fields><string name="label" required="1"/><bool name="active" required="true" default="false"/></fields></entity></entities>"#
            );
            index
                .index(&ParsedFile::new(&path, source.into_bytes()))
                .unwrap();
        };
        let index = ExtensionIndexer::new(cache.path(), None).unwrap();
        update(&index, "ce_item");
        let entities = index.custom_entities(&path).unwrap();
        assert_eq!(entities.len(), 1);
        assert_eq!(entities[0].name.value, "ce_item");
        assert_eq!(entities[0].fields[0].name.value, "label");
        assert!(entities[0].fields[0].required_on_create);
        assert!(!entities[0].fields[1].required_on_create);
        assert!(index.custom_entities(&other).unwrap().is_empty());
        index.close().unwrap();
        let index = ExtensionIndexer::new(cache.path(), None).unwrap();
        let entities = index.custom_entities(&path).unwrap();
        assert_eq!(entities.len(), 1);
        assert_eq!(entities[0].name.value, "ce_item");
        assert_eq!(entities[0].fields[0].name.value, "label");
        assert!(entities[0].fields[0].required_on_create);
        assert!(!entities[0].fields[1].required_on_create);
        let before = index.app_revision();
        update(&index, "ce_second");
        assert_ne!(index.app_revision(), before);
        let entities = index.custom_entities(&path).unwrap();
        assert_eq!(entities.len(), 1);
        assert_eq!(entities[0].name.value, "ce_second");
        index.removed_files(std::slice::from_ref(&path)).unwrap();
        assert!(index.custom_entities(&path).unwrap().is_empty());
        index.close().unwrap();
    }

    #[test]
    fn extension_indexer_reuses_prepared_php_analysis() {
        let php_cache = tempfile::tempdir().unwrap();
        let php_index = PhpIndex::open(php_cache.path(), None).unwrap();
        let cache = tempfile::tempdir().unwrap();
        let extension_index = ExtensionIndexer::new(cache.path(), None).unwrap();
        extension_index.set_php_index(Some(php_index.clone()));

        let file = ParsedFile::new(
            "/project/src/DemoPlugin.php",
            b"<?php\nnamespace App;\nuse Shopware\\Core\\Framework\\Plugin;\nfinal class DemoPlugin extends Plugin {}\n"
                .to_vec(),
        );
        let document = php_index.analyze_parsed_file(&file);
        let prepared = extension_index.prepare(&file).unwrap();
        assert!(Arc::ptr_eq(
            &document,
            &php_index.analyze_parsed_file(&file)
        ));
        extension_index
            .index_prepared(&file, prepared.as_ref())
            .unwrap();

        let indexed = extension_index.get_extension_by_name("DemoPlugin").unwrap();
        assert_eq!(indexed.kind, ShopwareExtensionType::Bundle);
        assert_eq!(indexed.path, file.path());
        assert_eq!(indexed.root_path(), filepath::from_slash("/project/src"));
        assert_eq!(
            indexed.administration_source_path(),
            filepath::from_slash("/project/src/Resources/app/administration/src")
        );
        extension_index.close().unwrap();
        php_index.close().unwrap();
    }

    #[test]
    fn indexes_bundles_without_php_index_and_app_manifests() {
        let cache = tempfile::tempdir().unwrap();
        let index = ExtensionIndexer::new(cache.path(), None).unwrap();
        index
            .index(&ParsedFile::new(
                "/project/custom/plugins/Demo/src/DemoBundle.php",
                b"<?php\nnamespace Demo;\nclass DemoBundle extends \\Shopware\\Core\\Framework\\Bundle {}\n".to_vec(),
            ))
            .unwrap();
        index
            .index(&ParsedFile::new(
                "/project/custom/apps/Acme/manifest.xml",
                b"<manifest><meta><name>Acme</name></meta><permissions><read>product</read></permissions></manifest>"
                    .to_vec(),
            ))
            .unwrap();
        let bundle = index.get_extension_by_name("DemoBundle").unwrap();
        assert_eq!(
            bundle.storefront_views_path(),
            filepath::from_slash("/project/custom/plugins/Demo/src/Resources/views")
        );
        let app = index
            .find_app_for_file("/project/custom/apps/Acme/Resources/scripts/a.twig")
            .unwrap()
            .unwrap();
        assert_eq!(app.name, "Acme");
        assert_eq!(
            app.root_path(),
            filepath::from_slash("/project/custom/apps/Acme")
        );
        assert_eq!(app.permissions.len(), 1);
        assert!(
            index
                .find_app_for_file("/project/custom/apps/Other/x")
                .unwrap()
                .is_none()
        );
        index
            .removed_files(&["/project/custom/apps/Acme/manifest.xml".to_owned()])
            .unwrap();
        assert!(index.get_extension_by_name("Acme").is_none());
        index.close().unwrap();
    }
}
