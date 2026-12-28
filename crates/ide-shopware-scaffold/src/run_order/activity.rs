//! Which plugins of the project are active, as far as the source tells.
//!
//! The shop keeps the state of its plugins in the database. Shopware's kernel
//! copies it into the container it compiles in development.

use std::collections::BTreeSet;

use swlsp_extension::{ExtensionIndexer, ShopwareExtensionType};
use swlsp_php::PhpIndex;
use swlsp_php_semantic::SymbolKind;
use swlsp_symfony::ServiceIndex;
use swlsp_uriutil::filepath;

const PLUGIN_CLASS: &str = "Shopware\\Core\\Framework\\Plugin";

struct Plugin {
    name: String,
    /// The directory of the plugin class, which also holds its configuration.
    root: String,
    active: bool,
}

#[derive(Default)]
pub(super) struct Activity {
    plugins: Vec<Plugin>,
    /// Plugins of the project the compiled container does not know.
    unlisted: BTreeSet<String>,
}

impl Activity {
    pub(super) fn read(
        services: &ServiceIndex,
        extensions: &ExtensionIndexer,
        php: &PhpIndex,
    ) -> Activity {
        let mut result = Activity::default();
        for plugin in services.container_catalog().plugins() {
            // The container may come from another machine, so its paths say
            // nothing here.
            if let Some(class) = php.find_class(&plugin.base_class) {
                result.plugins.push(Plugin {
                    name: plugin.name,
                    root: filepath::dir(&class.path),
                    active: plugin.active,
                });
            }
        }
        if !result.known() {
            return result;
        }
        for extension in extensions.get_all().unwrap_or_default().iter() {
            let listed = result
                .plugins
                .iter()
                .any(|plugin| plugin.root == extension.root_path());
            if listed || extension.kind != ShopwareExtensionType::Bundle {
                continue;
            }
            let is_plugin = php
                .semantic_document(&extension.path)
                .is_some_and(|document| {
                    document.symbols.iter().any(|class| {
                        class.kind == SymbolKind::Class
                            && php.is_subtype_of(&class.fully_qualified, PLUGIN_CLASS)
                    })
                });
            if is_plugin {
                result.unlisted.insert(extension.name.clone());
            }
        }
        result
    }

    /// Whether a compiled container tells the state of the plugins.
    pub(super) fn known(&self) -> bool {
        !self.plugins.is_empty()
    }

    pub(super) fn is_unlisted(&self, extension: &str) -> bool {
        self.unlisted.contains(extension)
    }

    /// The name of the plugin `path` belongs to, when that is not active.
    pub(super) fn inactive_plugin(&self, path: &str) -> Option<&str> {
        self.plugins
            .iter()
            .filter(|plugin| filepath::rel_within(&plugin.root, path).is_some())
            .max_by_key(|plugin| plugin.root.len())
            .filter(|plugin| !plugin.active)
            .map(|plugin| plugin.name.as_str())
    }
}

/// Why a class of an inactive plugin never runs.
pub(super) fn reason(plugin: &str) -> String {
    format!("The plugin {plugin} is not active.")
}
