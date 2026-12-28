//! The oldest Shopware version the code of a file has to run on.
//!
//! A project runs on the one version it has installed. An extension states
//! the versions it supports in its `composer.json`
//! (`"shopware/core": "~6.6.0 || ~6.7.0"`), and its code has to work on the
//! oldest of them: a rewrite to what only a newer version offers would break
//! the others.

use std::borrow::Cow;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use swlsp_php_project::{Version, constraint_lower_bound};

use crate::version::{ResolvedVersion, VersionSource};

const SHOPWARE_PACKAGES: &[&str] = &[
    "shopware/core",
    "shopware/platform",
    "shopware/administration",
    "shopware/storefront",
];
const EXTENSION_TYPES: &[&str] = &["shopware-platform-plugin", "shopware-bundle"];
/// Where extensions live below a project root.
const EXTENSION_DIRECTORIES: &[&str] = &["custom/plugins", "custom/static-plugins"];

/// The installed Shopware version and, per extension, the oldest version
/// its `composer.json` supports. Read once; cheap to clone.
#[derive(Clone, Debug, Default)]
pub struct SupportedVersions {
    installed: ResolvedVersion,
    /// Extension roots with their oldest supported version.
    extensions: Arc<[(PathBuf, Version)]>,
}

impl From<ResolvedVersion> for SupportedVersions {
    /// No extension states its own range: every file runs on `installed`.
    fn from(installed: ResolvedVersion) -> Self {
        Self {
            installed,
            extensions: Arc::from([]),
        }
    }
}

#[derive(Deserialize, Default)]
struct ExtensionComposer {
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    require: std::collections::BTreeMap<String, serde_json::Value>,
}

impl SupportedVersions {
    /// Reads the `composer.json` of the root, when the root is an extension
    /// itself, and of the extensions below it. A file that cannot be read
    /// or says nothing usable is skipped.
    pub fn discover(root: impl AsRef<Path>, installed: ResolvedVersion) -> Self {
        let root = root.as_ref();
        let mut candidates = vec![root.to_path_buf()];
        for directory in EXTENSION_DIRECTORIES {
            let Ok(entries) = std::fs::read_dir(root.join(directory)) else {
                continue;
            };
            candidates.extend(entries.flatten().map(|entry| entry.path()));
        }
        candidates.sort();
        let extensions: Vec<(PathBuf, Version)> = candidates
            .into_iter()
            .filter_map(|directory| {
                let content = std::fs::read(directory.join("composer.json")).ok()?;
                Some((directory, minimum_in_composer(&content)?))
            })
            .collect();
        Self {
            installed,
            extensions: Arc::from(extensions),
        }
    }

    /// The version the project has installed or was told to target.
    pub fn installed(&self) -> ResolvedVersion {
        self.installed
    }

    /// The oldest version the file at `path` has to run on: the lower
    /// bound of the extension owning it, when that is older than the
    /// installed version or nothing is installed. An explicitly configured
    /// target version always wins.
    pub fn minimum_for(&self, path: impl AsRef<Path>) -> ResolvedVersion {
        if self.installed.source == VersionSource::Explicit {
            return self.installed;
        }
        let path = path.as_ref();
        let Some((_, minimum)) = self
            .extensions
            .iter()
            .filter(|(root, _)| path.starts_with(root))
            .max_by_key(|(root, _)| root.as_os_str().len())
        else {
            return self.installed;
        };
        if self.installed.known && self.installed.version <= *minimum {
            return self.installed;
        }
        ResolvedVersion {
            version: *minimum,
            source: VersionSource::ExtensionConstraint,
            known: true,
        }
    }

    /// [`Self::minimum_for`] for a document URI.
    pub fn minimum_for_uri(&self, uri: &str) -> ResolvedVersion {
        match swlsp_uriutil::path(uri) {
            Ok(path) => self.minimum_for(path),
            Err(_) => self.installed,
        }
    }
}

/// The oldest Shopware version an extension's `composer.json` supports;
/// `None` for anything but an extension, or without a usable constraint.
fn minimum_in_composer(content: &[u8]) -> Option<Version> {
    let composer: ExtensionComposer = serde_json::from_slice(content).ok()?;
    if !EXTENSION_TYPES.contains(&composer.kind.as_deref().unwrap_or("").trim()) {
        return None;
    }
    SHOPWARE_PACKAGES
        .iter()
        .find_map(|package| composer.require.get(*package))
        .and_then(|constraint| constraint.as_str())
        .and_then(constraint_lower_bound)
}

#[derive(Default)]
struct PhpManifest {
    require: PhpRequire,
    platform_php: Option<Field>,
}

#[derive(Default)]
struct PhpRequire {
    php: Option<Field>,
    shopware: [Option<Field>; SHOPWARE_PACKAGES.len()],
}

enum Field {
    String(String),
    Invalid,
}

impl Field {
    fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            Self::Invalid => None,
        }
    }
}

/// Generates `Visitor` fallbacks that drain any unexpected JSON value into
/// `IgnoredAny` without building a DOM.
macro_rules! ignore_other_json {
    ($value:ty, $fallback:expr) => {
        fn visit_bool<E: de::Error>(self, _: bool) -> Result<$value, E> {
            Ok($fallback)
        }
        fn visit_i64<E: de::Error>(self, _: i64) -> Result<$value, E> {
            Ok($fallback)
        }
        fn visit_u64<E: de::Error>(self, _: u64) -> Result<$value, E> {
            Ok($fallback)
        }
        fn visit_f64<E: de::Error>(self, _: f64) -> Result<$value, E> {
            Ok($fallback)
        }
        fn visit_unit<E: de::Error>(self) -> Result<$value, E> {
            Ok($fallback)
        }
        fn visit_none<E: de::Error>(self) -> Result<$value, E> {
            Ok($fallback)
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<$value, A::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok($fallback)
        }
    };
}

impl<'de> Deserialize<'de> for Field {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FieldVisitor;
        impl<'de> Visitor<'de> for FieldVisitor {
            type Value = Field;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON value")
            }
            fn visit_str<E: de::Error>(self, value: &str) -> Result<Field, E> {
                Ok(Field::String(value.to_owned()))
            }
            fn visit_string<E: de::Error>(self, value: String) -> Result<Field, E> {
                Ok(Field::String(value))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Field, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Field::Invalid)
            }
            ignore_other_json!(Field, Field::Invalid);
        }
        deserializer.deserialize_any(FieldVisitor)
    }
}

impl<'de> Deserialize<'de> for PhpRequire {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RequireVisitor;
        impl<'de> Visitor<'de> for RequireVisitor {
            type Value = PhpRequire;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a require map")
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<PhpRequire, E> {
                Ok(PhpRequire::default())
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<PhpRequire, A::Error> {
                let mut require = PhpRequire::default();
                while let Some(key) = map.next_key::<Cow<'de, str>>()? {
                    if key == "php" {
                        require.php = Some(map.next_value()?);
                    } else if let Some(slot) = SHOPWARE_PACKAGES.iter().position(|&p| p == key) {
                        require.shopware[slot] = Some(map.next_value()?);
                    } else {
                        let _: IgnoredAny = map.next_value()?;
                    }
                }
                Ok(require)
            }
            ignore_other_json!(PhpRequire, PhpRequire::default());
        }
        deserializer.deserialize_any(RequireVisitor)
    }
}

struct PlatformPhp(Option<Field>);

impl<'de> Deserialize<'de> for PlatformPhp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct PlatformVisitor;
        impl<'de> Visitor<'de> for PlatformVisitor {
            type Value = PlatformPhp;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a platform map")
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<PlatformPhp, E> {
                Ok(PlatformPhp(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<PlatformPhp, A::Error> {
                let mut php = None;
                while let Some(key) = map.next_key::<Cow<'de, str>>()? {
                    if key == "php" {
                        php = Some(map.next_value()?);
                    } else {
                        let _: IgnoredAny = map.next_value()?;
                    }
                }
                Ok(PlatformPhp(php))
            }
            ignore_other_json!(PlatformPhp, PlatformPhp(None));
        }
        deserializer.deserialize_any(PlatformVisitor)
    }
}

struct ConfigPlatform(Option<Field>);

impl<'de> Deserialize<'de> for ConfigPlatform {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ConfigVisitor;
        impl<'de> Visitor<'de> for ConfigVisitor {
            type Value = ConfigPlatform;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a config map")
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<ConfigPlatform, E> {
                Ok(ConfigPlatform(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<ConfigPlatform, A::Error> {
                let mut php = None;
                while let Some(key) = map.next_key::<Cow<'de, str>>()? {
                    if key == "platform" {
                        php = map.next_value::<PlatformPhp>()?.0;
                    } else {
                        let _: IgnoredAny = map.next_value()?;
                    }
                }
                Ok(ConfigPlatform(php))
            }
            ignore_other_json!(ConfigPlatform, ConfigPlatform(None));
        }
        deserializer.deserialize_any(ConfigVisitor)
    }
}

impl<'de> Deserialize<'de> for PhpManifest {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ManifestVisitor;
        impl<'de> Visitor<'de> for ManifestVisitor {
            type Value = PhpManifest;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a composer.json object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<PhpManifest, A::Error> {
                let mut manifest = PhpManifest::default();
                while let Some(key) = map.next_key::<Cow<'de, str>>()? {
                    match key.as_ref() {
                        "require" => manifest.require = map.next_value()?,
                        "config" => manifest.platform_php = map.next_value::<ConfigPlatform>()?.0,
                        _ => {
                            let _: IgnoredAny = map.next_value()?;
                        }
                    }
                }
                Ok(manifest)
            }
        }
        deserializer.deserialize_map(ManifestVisitor)
    }
}

/// PHP syntax compatibility follows the package's declared PHP target:
/// `require.php` first, then `config.platform.php`, and finally the PHP
/// minimum of a required Shopware package as a fallback.
pub fn minimum_php(content: &[u8]) -> Option<Version> {
    let manifest: PhpManifest = serde_json::from_slice(content).ok()?;
    if let Some(php) = &manifest.require.php {
        let constraint = php.as_str()?;
        if constraint.trim() != "*" {
            return constraint_lower_bound(constraint);
        }
    }
    if let Some(platform) = &manifest.platform_php
        && let Some(version) = platform.as_str().and_then(constraint_lower_bound)
    {
        return Some(version);
    }
    let shopware = manifest.require.shopware.iter().flatten().next()?;
    let version = constraint_lower_bound(shopware.as_str()?)?;
    // Release boundaries from FriendsOfShopware/shopware-static-data,
    // data/php-version.json. Do not extrapolate to unknown release lines.
    let (major, minor) = match (version.major, version.minor, version.patch) {
        (6, 0..=3, _) => (7, 2),
        (6, 4, 0..=1) => (7, 4),
        (6, 4, _) => (8, 0),
        (6, 5, _) => (8, 1),
        (6, 6..=7, _) => (8, 2),
        _ => return None,
    };
    Some(Version::new(major, minor, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(major: i64, minor: i64, patch: i64) -> Version {
        Version::new(major, minor, patch)
    }

    fn installed(minor: i64, source: VersionSource) -> ResolvedVersion {
        ResolvedVersion {
            version: version(6, minor, 16),
            source,
            known: true,
        }
    }

    #[test]
    fn the_lower_bound_is_the_smallest_of_the_alternatives() {
        for (constraint, bound) in [
            ("~6.6.0 || ~6.7.0", Some(version(6, 6, 0))),
            ("~6.7.0||~6.6.4", Some(version(6, 6, 4))),
            ("^6.7", Some(version(6, 7, 0))),
            (">=6.5.8 <6.8", Some(version(6, 5, 8))),
            (">=6.6,<6.7.2", Some(version(6, 6, 0))),
            ("6.6.0 - 6.7.5", Some(version(6, 6, 0))),
            ("6.7.1.0", Some(version(6, 7, 1))),
            ("v6.6.10.2 | ~6.7", Some(version(6, 6, 10))),
            // Any version may be meant.
            ("*", None),
            ("<6.7", None),
            ("~6.6.0 || dev-trunk", None),
            ("", None),
        ] {
            assert_eq!(constraint_lower_bound(constraint), bound, "{constraint}");
        }
    }

    #[test]
    fn php_minimum_tracks_release_boundaries_and_explicit_requirements() {
        for (core, expected) in [
            ("^6.0", (7, 2)),
            ("6.3.5.4", (7, 2)),
            ("6.4.0.0", (7, 4)),
            ("6.4.1.1", (7, 4)),
            ("6.4.2.0", (8, 0)),
            ("~6.4.20", (8, 0)),
            ("^6.5", (8, 1)),
            ("^6.6", (8, 2)),
            ("~6.7.0", (8, 2)),
            ("~6.7 || ^6.5", (8, 1)),
        ] {
            let manifest = serde_json::json!({"require":{"shopware/core":core}});
            assert_eq!(
                minimum_php(manifest.to_string().as_bytes()),
                Some(Version::new(expected.0, expected.1, 0)),
                "{core}"
            );
        }
        let explicit = br#"{
            "require":{"php":"^8.4 || < 8.4 >= 8.0 >=8.1","shopware/core":"^6.6"},
            "config":{"platform":{"php":"8.3"}}
        }"#;
        assert_eq!(minimum_php(explicit), Some(Version::new(8, 1, 0)));
        assert_eq!(
            minimum_php(br#"{"require":{"shopware/core":"^6.8"}}"#),
            None
        );
        assert_eq!(minimum_php(br#"{"require":{"php":"< 8.2 || ^8.4"}}"#), None);
        assert_eq!(
            minimum_php(br#"{"config":{"platform":{"php":"8.3"}}}"#),
            Some(Version::new(8, 3, 0))
        );
        // config.platform.php overrides the inferred Shopware package floor when
        // require.php is absent or a wildcard, while disabled/blank platform entries
        // fall back to the Shopware requirement.
        assert_eq!(
            minimum_php(
                br#"{"require":{"shopware/core":"6.7.17.1"},"config":{"platform":{"php":"8.5"}}}"#
            ),
            Some(Version::new(8, 5, 0))
        );
        assert_eq!(
            minimum_php(
                br#"{"require":{"php":"*","shopware/core":"6.7.17.1"},"config":{"platform":{"php":"8.5"}}}"#
            ),
            Some(Version::new(8, 5, 0))
        );
        assert_eq!(
            minimum_php(
                br#"{"require":{"shopware/core":"^6.8"},"config":{"platform":{"php":"8.5"}}}"#
            ),
            Some(Version::new(8, 5, 0))
        );
        assert_eq!(
            minimum_php(
                br#"{"require":{"shopware/core":"~6.6.0"},"config":{"platform":{"php":false}}}"#
            ),
            Some(Version::new(8, 2, 0))
        );
        assert_eq!(
            minimum_php(
                br#"{"require":{"shopware/core":"~6.6.0"},"config":{"platform":{"php":""}}}"#
            ),
            Some(Version::new(8, 2, 0))
        );
        // Other Shopware packages and wildcard php requirements fall through cleanly.
        assert_eq!(
            minimum_php(br#"{"require":{"shopware/platform":"~6.4.0"}}"#),
            Some(Version::new(7, 4, 0))
        );
        assert_eq!(
            minimum_php(br#"{"require":{"shopware/storefront":"~6.6.0"}}"#),
            Some(Version::new(8, 2, 0))
        );
        assert_eq!(
            minimum_php(br#"{"require":{"shopware/administration":"~6.5.0"}}"#),
            Some(Version::new(8, 1, 0))
        );
        assert_eq!(
            minimum_php(br#"{"require":{"php":"*","shopware/core":"~6.6.0"}}"#),
            Some(Version::new(8, 2, 0))
        );
        assert_eq!(
            minimum_php(br#"{"require":{"php":"^8.2"},"config":[]}"#),
            Some(Version::new(8, 2, 0))
        );
        assert_eq!(
            minimum_php(br#"{"require":[],"config":{"platform":{"php":"8.3"}}}"#),
            Some(Version::new(8, 3, 0))
        );
        assert_eq!(minimum_php(br#"{"require":{"php":123}}"#), None);
    }

    #[test]
    fn an_extension_runs_on_the_oldest_version_it_supports() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let write = |path: &str, content: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        };
        // A shop: its own constraint says nothing, the lock file does.
        write(
            "composer.json",
            r#"{"type":"project","require":{"shopware/core":"~6.5.0"}}"#,
        );
        write(
            "custom/plugins/Both/composer.json",
            r#"{"type":"shopware-platform-plugin","require":{"shopware/core":"~6.6.0 || ~6.7.0"}}"#,
        );
        write(
            "custom/plugins/Current/composer.json",
            r#"{"type":"shopware-platform-plugin","require":{"shopware/core":"~6.7.0"}}"#,
        );
        write(
            "custom/static-plugins/Next/composer.json",
            r#"{"type":"shopware-platform-plugin","require":{"shopware/core":"~6.8.0"}}"#,
        );
        write(
            "custom/plugins/Any/composer.json",
            r#"{"type":"shopware-platform-plugin","require":{"shopware/core":"*"}}"#,
        );
        write("custom/plugins/Broken/composer.json", "{");
        write(
            "custom/plugins/Library/composer.json",
            r#"{"type":"library","require":{"shopware/core":"~6.4.0"}}"#,
        );
        let lock = installed(7, VersionSource::ComposerLock);
        let versions = SupportedVersions::discover(root, lock);
        let minimum = |path: &str| {
            let resolved = versions.minimum_for(root.join(path));
            (resolved.version, resolved.source, resolved.known)
        };
        assert_eq!(
            minimum("custom/plugins/Both/src/Service.php"),
            (version(6, 6, 0), VersionSource::ExtensionConstraint, true)
        );
        // Also within a minor: the plugin has to run on its first patch.
        assert_eq!(
            minimum("custom/plugins/Current/src/Service.php"),
            (version(6, 7, 0), VersionSource::ExtensionConstraint, true)
        );
        // A later range, no range, no extension: the installed version.
        for path in [
            "custom/static-plugins/Next/src/Service.php",
            "custom/plugins/Any/src/Service.php",
            "custom/plugins/Broken/src/Service.php",
            "custom/plugins/Library/src/Service.php",
            "custom/plugins/BothOther/src/Service.php",
            "src/Service.php",
        ] {
            assert_eq!(minimum(path), (lock.version, lock.source, true), "{path}");
        }
        assert_eq!(versions.installed(), lock);

        // A configured target version is a decision: it applies everywhere.
        let explicit = installed(7, VersionSource::Explicit);
        let versions = SupportedVersions::discover(root, explicit);
        assert_eq!(
            versions.minimum_for(root.join("custom/plugins/Both/src/Service.php")),
            explicit
        );

        // An extension checked on its own, with nothing installed.
        let plugin = root.join("custom/plugins/Both");
        let versions = SupportedVersions::discover(&plugin, ResolvedVersion::default());
        let resolved = versions.minimum_for(plugin.join("src/Service.php"));
        assert_eq!((resolved.version, resolved.known), (version(6, 6, 0), true));
        assert!(
            !SupportedVersions::from(ResolvedVersion::default())
                .minimum_for("/a")
                .known
        );
    }
}
