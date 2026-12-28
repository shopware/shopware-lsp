use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::json;
use swlsp_uriutil::filepath;

/// Narrow read view over indexed extension paths so `swlsp-theme` does not
/// depend on `swlsp-extension` or `swlsp-php`.
pub trait ExtensionPaths: Send + Sync {
    fn revision(&self) -> u64;
    fn paths(&self) -> Vec<String>;
}

const ICON_DIRECTORY: [&str; 6] = ["Resources", "app", "storefront", "dist", "assets", "icon"];

/// How often [`IconProvider::revision`] re-lists the icon directories, which
/// live outside the scanner.
const RECHECK_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Default)]
struct IconRevision {
    checked_at: Option<Instant>,
    fingerprint: u64,
    revision: u64,
}

/// Lists Storefront icon packs and icons of indexed extensions and the
/// Shopware Storefront itself.
pub struct IconProvider {
    project_root: String,
    extension_paths: Arc<dyn ExtensionPaths>,
    tracked: Mutex<IconRevision>,
}

impl IconProvider {
    pub fn new(project_root: impl Into<String>, extension_paths: Arc<dyn ExtensionPaths>) -> Self {
        Self {
            project_root: project_root.into(),
            extension_paths,
            tracked: Mutex::default(),
        }
    }

    /// Advances whenever the icon packs or icons change: the indexed
    /// extensions, and the icon files themselves, which are re-listed at most
    /// every [`RECHECK_INTERVAL`] because the scanner does not see them.
    pub fn revision(&self) -> u64 {
        let extensions = self.extension_paths.revision();
        let mut tracked = self.tracked.lock().unwrap_or_else(PoisonError::into_inner);
        if tracked
            .checked_at
            .is_none_or(|checked_at| checked_at.elapsed() >= RECHECK_INTERVAL)
        {
            tracked.checked_at = Some(Instant::now());
            let fingerprint = self.fingerprint();
            if fingerprint != tracked.fingerprint {
                tracked.fingerprint = fingerprint;
                tracked.revision += 1;
            }
        }
        extensions + tracked.revision
    }

    /// A hash of every extension's icon directory listing.
    fn fingerprint(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        for extension in self.extensions() {
            let mut packs = Self::pack_directories(&extension);
            packs.sort();
            for (name, pack) in packs {
                name.hash(&mut hasher);
                pack.hash(&mut hasher);
                let Ok(icons) = std::fs::read_dir(&pack) else {
                    continue;
                };
                let mut icons: Vec<_> = icons.flatten().map(|entry| entry.file_name()).collect();
                icons.sort();
                icons.hash(&mut hasher);
            }
        }
        hasher.finish()
    }

    fn extensions(&self) -> Vec<String> {
        let mut extensions = self.extension_paths.paths();
        let defaults = [
            filepath::join(&[self.project_root.as_str(), "src", "Storefront"]),
            filepath::join(&[
                self.project_root.as_str(),
                "vendor",
                "shopware",
                "storefront",
            ]),
            filepath::join(&[
                self.project_root.as_str(),
                "vendor",
                "shopware",
                "platform",
                "src",
                "Storefront",
            ]),
        ];
        // Only the first existing default Storefront is added.
        if let Some(path) = defaults.into_iter().find(|path| Path::new(path).exists()) {
            extensions.push(path);
        }
        extensions
    }

    /// The extension root: bundle extensions point at their class file,
    /// `Resources/` is next to it.
    fn extension_root(path: &str) -> String {
        if filepath::ext(path).eq_ignore_ascii_case(".php") {
            filepath::dir(path)
        } else {
            path.to_owned()
        }
    }

    fn icon_directory(path: &str, rest: &[&str]) -> String {
        let base = Self::extension_root(path);
        let mut parts = vec![base.as_str()];
        parts.extend(ICON_DIRECTORY);
        parts.extend(rest);
        filepath::join(&parts)
    }

    /// The icon pack directories named in an extension's `theme.json`
    /// `iconSets` (relative to `Resources/`).
    fn declared_pack_directories(path: &str) -> Vec<(String, String)> {
        let root = Self::extension_root(path);
        let resources = filepath::join(&[root.as_str(), "Resources"]);
        let mut result = Vec::new();
        let Ok(source) = std::fs::read(filepath::join(&[resources.as_str(), "theme.json"])) else {
            return result;
        };
        let text = String::from_utf8_lossy(&source);
        let parse = swlsp_parser_json::parse(&text);
        let Some(sets) =
            json::root_value(&parse.tree.root()).and_then(|root| json::property(&root, "iconSets"))
        else {
            return result;
        };
        for pair in json::pairs(&sets) {
            let (Some(name), Some(path)) = (json::pair_key(&pair), json::pair_value(&pair)) else {
                continue;
            };
            let (name, path) = (json::string_value(&name), json::string_value(&path));
            if name.is_empty() || path.is_empty() {
                continue;
            }
            let directory = if Path::new(&path).is_absolute() {
                path
            } else {
                filepath::join(&[resources.as_str(), path.as_str()])
            };
            result.push((name, directory));
        }
        result
    }

    /// The icon pack directories of an extension: those its `theme.json`
    /// names under `iconSets` (relative to `Resources/`), and the packs in
    /// the built default directory.
    fn pack_directories(path: &str) -> Vec<(String, String)> {
        let mut result = Self::declared_pack_directories(path);
        if let Ok(entries) = std::fs::read_dir(Self::icon_directory(path, &[])) {
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if !result.iter().any(|(pack, _)| *pack == name) {
                        result.push((name, entry.path().to_string_lossy().into_owned()));
                    }
                }
            }
        }
        result
    }

    /// Whether any extension declares `pack` in `theme.json` `iconSets`,
    /// regardless of whether its directory has been populated on disk.
    pub fn is_pack_declared(&self, pack: &str) -> bool {
        self.extensions().iter().any(|extension| {
            Self::declared_pack_directories(extension)
                .iter()
                .any(|(name, _)| name == pack)
        })
    }

    /// Distinct icon pack directory names, sorted.
    pub fn icon_packs(&self) -> Vec<String> {
        let mut packs = BTreeSet::new();
        for extension in self.extensions() {
            for (pack, directory) in Self::pack_directories(&extension) {
                if Path::new(&directory).is_dir() {
                    packs.insert(pack);
                }
            }
        }
        packs.into_iter().collect()
    }

    /// Distinct icon names (`.svg` files without extension) of `pack`, sorted.
    pub fn icons(&self, pack: &str) -> Vec<String> {
        let mut icons = BTreeSet::new();
        for extension in self.extensions() {
            let Some((_, directory)) = Self::pack_directories(&extension)
                .into_iter()
                .find(|(name, _)| name == pack)
            else {
                continue;
            };
            let Ok(entries) = std::fs::read_dir(&directory) else {
                continue;
            };
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if let Some(icon) = name.strip_suffix(".svg") {
                    icons.insert(icon.to_owned());
                }
            }
        }
        icons.into_iter().collect()
    }

    /// The first existing file of `icon` in `pack`, or an empty string.
    pub fn icon(&self, pack: &str, icon: &str) -> String {
        let file = format!("{icon}.svg");
        self.extensions()
            .iter()
            .filter_map(|extension| {
                Self::pack_directories(extension)
                    .into_iter()
                    .find(|(name, _)| name == pack)
                    .map(|(_, directory)| filepath::join(&[directory.as_str(), file.as_str()]))
            })
            .find(|path| Path::new(path).exists())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct StaticExtensions(Vec<String>);

    impl ExtensionPaths for StaticExtensions {
        fn revision(&self) -> u64 {
            1
        }
        fn paths(&self) -> Vec<String> {
            self.0.clone()
        }
    }

    #[test]
    fn lists_icon_packs_from_default_storefront_and_extensions() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path().to_string_lossy().into_owned();
        let storefront = format!("{root}/src/Storefront/Resources/app/storefront/dist/assets/icon");
        std::fs::create_dir_all(format!("{storefront}/default")).unwrap();
        std::fs::write(format!("{storefront}/default/arrow.svg"), "<svg/>").unwrap();
        std::fs::write(format!("{storefront}/default/readme.txt"), "").unwrap();
        let plugin = format!("{root}/custom/plugins/Demo/src");
        let plugin_icons = format!("{plugin}/Resources/app/storefront/dist/assets/icon");
        std::fs::create_dir_all(format!("{plugin_icons}/custom")).unwrap();
        std::fs::create_dir_all(format!("{plugin_icons}/default")).unwrap();
        std::fs::write(format!("{plugin_icons}/default/arrow.svg"), "<svg/>").unwrap();
        std::fs::write(format!("{plugin_icons}/custom/star.svg"), "<svg/>").unwrap();
        // A pack `theme.json` names lives where it says, relative to
        // `Resources/`.
        let source_icons = format!("{plugin}/Resources/app/storefront/src/assets/icon/brand");
        std::fs::create_dir_all(&source_icons).unwrap();
        std::fs::write(format!("{source_icons}/car.svg"), "<svg/>").unwrap();
        std::fs::write(
            format!("{plugin}/Resources/theme.json"),
            r#"{"iconSets": {"brand": "app/storefront/src/assets/icon/brand", "ionicons": "app/storefront/src/assets/icon/ionicons"}}"#,
        )
        .unwrap();

        let extensions = Arc::new(StaticExtensions(vec![format!("{plugin}/Demo.php")]));
        // Bundle paths point at the class file; its `Resources/` sibling
        // holds the plugin icons.
        let provider = IconProvider::new(root.clone(), extensions);
        assert_eq!(provider.icon_packs(), ["brand", "custom", "default"]);
        assert!(provider.is_pack_declared("brand"));
        assert!(provider.is_pack_declared("ionicons"));
        assert!(!provider.is_pack_declared("unknown"));
        assert!(provider.icons("ionicons").is_empty());
        assert_eq!(provider.icons("default"), ["arrow"]);
        assert_eq!(provider.icons("custom"), ["star"]);
        assert_eq!(provider.icons("brand"), ["car"]);
        assert_eq!(
            provider.icon("brand", "car"),
            filepath::join(&[&source_icons, "car.svg"])
        );
        assert_eq!(
            provider.icon("custom", "star"),
            filepath::join(&[&plugin_icons, "custom/star.svg"])
        );
        // Extension icons override the default Storefront icon of the same
        // pack and name.
        assert_eq!(
            provider.icon("default", "arrow"),
            filepath::join(&[&plugin_icons, "default/arrow.svg"])
        );
        assert_eq!(provider.icon("default", "missing"), "");
    }

    #[test]
    fn revision_follows_icon_files_and_extensions() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path().to_string_lossy().into_owned();
        let icons =
            format!("{root}/src/Storefront/Resources/app/storefront/dist/assets/icon/default");
        std::fs::create_dir_all(&icons).unwrap();
        std::fs::write(format!("{icons}/arrow.svg"), "<svg/>").unwrap();
        let provider = IconProvider::new(root, Arc::new(StaticExtensions(Vec::new())));

        let first = provider.revision();
        std::thread::sleep(RECHECK_INTERVAL + Duration::from_millis(50));
        assert_eq!(provider.revision(), first, "unchanged icons");

        std::fs::write(format!("{icons}/star.svg"), "<svg/>").unwrap();
        // Within the interval the directories are not listed again.
        assert_eq!(provider.revision(), first);
        std::thread::sleep(RECHECK_INTERVAL + Duration::from_millis(50));
        assert_ne!(provider.revision(), first, "added icon");
    }
}
