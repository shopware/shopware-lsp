//! Where an artifact goes when the caller names only its plugin.

use swlsp_shopware_entityschema::find_plugin_context;

use crate::scaffold::{Provider, paths};

/// The sources of the Administration below the PHP sources of a plugin.
const ADMIN_DIRECTORY: &str = "Resources/app/administration/src";

/// The kinds that are written below the sources of the Administration.
pub(crate) fn is_admin_kind(kind: &str) -> bool {
    matches!(
        kind,
        "admin-component" | "admin-module" | "cms-block" | "cms-element"
    )
}

/// The directory a kind creates by itself, so that naming it does not nest
/// it twice.
fn own_directory(kind: &str) -> &'static str {
    match kind {
        "migration" => "Migration",
        "scheduled-task" => "ScheduledTask",
        _ => "",
    }
}

impl Provider {
    /// The directory `kind` belongs to when `directory` is the root of a
    /// plugin or of its sources, where the class would not be autoloaded
    /// and the Administration would not find the file. Any other directory
    /// is the choice of the caller.
    pub(crate) fn artifact_directory(&self, directory: String, kind: &str) -> String {
        // A new extension goes beside the plugins, the parts of an app
        // below its manifest.
        if kind == "plugin" || kind == "app" || kind.starts_with("app-") {
            return directory;
        }
        let Ok(plugin) = find_plugin_context(&self.root, &directory) else {
            return directory;
        };
        let is = |path: &str| {
            paths::resolved_directory_path(path) == paths::resolved_directory_path(&directory)
        };
        let own = own_directory(kind);
        if !own.is_empty() && is(&paths::join(&[&plugin.source_root, own])) {
            return plugin.source_root;
        }
        if !is(&plugin.root) && !is(&plugin.source_root) {
            return directory;
        }
        if is_admin_kind(kind) {
            paths::join(&[&plugin.source_root, ADMIN_DIRECTORY])
        } else {
            plugin.source_root
        }
    }
}
