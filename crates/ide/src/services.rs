//! The workspace's domain indexes, as the domains see them.
//!
//! Core language-neutral infrastructure (`paths`, `symbols`, `php`) sits on
//! [`Services`] directly. Domain indexes live in a type-erased registry so
//! `swlsp-ide` does not depend on any domain index crate; `swlsp-app` populates
//! every enabled domain index once at workspace construction time.

use std::any::{Any, TypeId};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use swlsp_indexer::{FileScanner, WorkspaceSymbolCatalog};
use swlsp_lsp::RenameProvider;
use swlsp_php::PhpIndex;

/// Core services plus the type-erased registry of domain indexes.
/// Indexes of disabled structural domains (`scss`, `administration`) are absent.
#[derive(Clone)]
pub struct Services {
    pub root: String,
    pub paths: Arc<FileScanner>,
    pub symbols: Arc<WorkspaceSymbolCatalog>,
    pub php: PhpIndex,
    /// Base PHP rename provider used by domains that extend PHP renames.
    pub php_rename: Arc<dyn RenameProvider>,
    /// Per-package PHP syntax minimums derived from indexed `composer.json` manifests.
    pub php_language_levels: Arc<swlsp_php::LanguageLevels>,
    /// The entities a repository search may load in full.
    pub small_entities: Arc<BTreeSet<String>>,
    /// The PHP formatter keeps `<?php declare(strict_types=1);` on one line.
    pub php_declare_on_opening_tag: bool,
    /// The length the PHP formatter splits lines at, when configured.
    pub php_line_width: Option<u32>,
    registry: HashMap<TypeId, Arc<dyn Any + Send + Sync>>,
}

impl Services {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        root: String,
        paths: Arc<FileScanner>,
        symbols: Arc<WorkspaceSymbolCatalog>,
        php: PhpIndex,
        php_rename: Arc<dyn RenameProvider>,
        php_language_levels: Arc<swlsp_php::LanguageLevels>,
        small_entities: Arc<BTreeSet<String>>,
        php_declare_on_opening_tag: bool,
        php_line_width: Option<u32>,
    ) -> Self {
        Self {
            root,
            paths,
            symbols,
            php,
            php_rename,
            php_language_levels,
            small_entities,
            php_declare_on_opening_tag,
            php_line_width,
            registry: HashMap::new(),
        }
    }

    /// Registers a shared service handle by concrete type.
    pub fn insert<T: Send + Sync + 'static>(&mut self, service: Arc<T>) {
        self.registry.insert(TypeId::of::<T>(), service);
    }

    /// Registers an optional shared service handle when present.
    pub fn insert_option<T: Send + Sync + 'static>(&mut self, service: Option<Arc<T>>) {
        if let Some(service) = service {
            self.insert(service);
        }
    }

    /// Registers a plain value by concrete type.
    pub fn insert_value<T: Send + Sync + 'static>(&mut self, value: T) {
        self.insert(Arc::new(value));
    }

    /// Looks up an optional registered service handle.
    pub fn get<T: Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        self.registry
            .get(&TypeId::of::<T>())
            .cloned()
            .and_then(|service| service.downcast::<T>().ok())
    }

    /// Returns a required registered service handle.
    pub fn require<T: Send + Sync + 'static>(&self) -> Arc<T> {
        self.get::<T>().unwrap_or_else(|| {
            panic!(
                "missing required workspace service: {}",
                std::any::type_name::<T>()
            )
        })
    }

    /// Returns a reference to a registered value or service.
    pub fn value<T: Send + Sync + 'static>(&self) -> &T {
        self.registry
            .get(&TypeId::of::<T>())
            .and_then(|service| service.downcast_ref::<T>())
            .unwrap_or_else(|| {
                panic!(
                    "missing required workspace service: {}",
                    std::any::type_name::<T>()
                )
            })
    }

    /// The PHP index, as the optional dependency most providers take.
    pub fn php(&self) -> Option<PhpIndex> {
        Some(self.php.clone())
    }
}
