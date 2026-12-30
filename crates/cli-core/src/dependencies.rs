//! Dependencies `check` needs but does not find: without them, everything a
//! project uses from a package is reported as undefined.

use std::path::Path;

const COMPOSER_NOTICE: &str = "Composer dependencies are not installed: classes, services and \
     templates of the required packages are unknown, so most findings may be wrong. Run \
     composer install before the check.";

const ADMINISTRATION_NOTICE: &str = "The Shopware Administration was not found: its components, \
     routes and snippets are unknown, so using them is reported as an error. Install \
     shopware/administration, or run the check in a Shopware project that contains the \
     extension.";

/// Where the Administration's sources are below a project root.
const ADMINISTRATION_DIRECTORIES: [&str; 4] = [
    "src/Administration",
    "vendor/shopware/administration",
    "vendor/shopware/shopware/src/Administration",
    "vendor/shopware/platform/src/Administration",
];

/// What is missing below `root` to check `files`.
pub(crate) fn notices(root: &str, files: &[String]) -> Vec<String> {
    let root = Path::new(root);
    if !composer_installed(root) {
        return vec![COMPOSER_NOTICE.to_owned()];
    }
    let administration = files.iter().any(|file| {
        file.replace('\\', "/")
            .contains("/Resources/app/administration/")
    });
    if administration
        && !ADMINISTRATION_DIRECTORIES
            .iter()
            .any(|directory| root.join(directory).is_dir())
    {
        return vec![ADMINISTRATION_NOTICE.to_owned()];
    }
    Vec::new()
}

/// Whether the packages `composer.json` requires are installed. True without
/// a readable `composer.json`, and when it only requires PHP and extensions.
fn composer_installed(root: &Path) -> bool {
    let Some(composer) = std::fs::read(root.join("composer.json"))
        .ok()
        .and_then(|data| serde_json::from_slice::<serde_json::Value>(&data).ok())
    else {
        return true;
    };
    // Platform packages (`php`, `ext-json`) have no vendor name.
    let requires_packages = composer["require"]
        .as_object()
        .is_some_and(|require| require.keys().any(|name| name.contains('/')));
    let vendor = composer["config"]["vendor-dir"]
        .as_str()
        .unwrap_or("vendor");
    !requires_packages || root.join(vendor).join("composer/installed.json").is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, path: &str, content: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn missing_dependencies_are_noted() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let check = |file: &str| notices(root.to_str().unwrap(), &[file.to_owned()]);
        let php = "/plugin/src/Plugin.php";
        let admin = "/plugin/src/Resources/app/administration/src/main.js";

        // An app has no composer.json.
        assert!(check(php).is_empty());
        write(
            root,
            "composer.json",
            r#"{"require":{"php":">=8.2","ext-json":"*"}}"#,
        );
        assert!(check(php).is_empty());

        write(
            root,
            "composer.json",
            r#"{"require":{"shopware/core":"*"},"config":{"vendor-dir":"lib"}}"#,
        );
        assert_eq!(check(php), [COMPOSER_NOTICE]);
        assert_eq!(check(admin), [COMPOSER_NOTICE]);
        write(root, "lib/composer/installed.json", "{}");
        assert!(check(php).is_empty());

        // An extension often requires shopware/core only.
        assert_eq!(check(admin), [ADMINISTRATION_NOTICE]);
        std::fs::create_dir_all(root.join("src/Administration")).unwrap();
        assert!(check(admin).is_empty());
    }
}
