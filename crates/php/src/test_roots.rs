//! The scanner normally skips tests. A nested Composer package may map its
//! own tests without being installed in the workspace's Composer project.
use super::{PhpIndex, clean_path, clean_within, read, write};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

#[derive(Default)]
pub(super) struct PackageTests {
    // Like the workspace mappings, these live for one project configuration.
    roots: RwLock<HashMap<PathBuf, Vec<String>>>,
}

impl PackageTests {
    pub(super) fn includes(&self, php: &PhpIndex, path: &str, directory: bool) -> bool {
        if !path.contains("tests") {
            return false;
        }
        let Some(model) = php.project() else {
            return false;
        };
        let root_clean = clean_path(&model.root);
        let root_path = Path::new(&root_clean);
        let clean_target = Path::new(path);
        let Ok(relative) = clean_target.strip_prefix(root_path) else {
            return false;
        };
        // Pick the outermost `tests` component so nested folders such as
        // `custom/plugins/Example/tests/unit/tests/` still resolve to the package.
        let Some(tests) = relative.ancestors().filter(|p| p.ends_with("tests")).last() else {
            return false;
        };
        let Some(package) = tests.parent().filter(|p| !p.as_os_str().is_empty()) else {
            return false;
        };
        if package.iter().any(|part| part == "vendor")
            || swlsp_indexer::should_skip_relative_path(&package.to_string_lossy())
            || relative.strip_prefix(tests).is_ok_and(|rest| {
                rest.iter().any(|part| {
                    let part = part.to_string_lossy();
                    part == "vendor"
                        || (part != "tests" && swlsp_indexer::should_skip_relative_path(&part))
                })
            })
        {
            return false;
        }
        let matches =
            |root: &String| clean_within(root, path) || (directory && clean_within(path, root));
        if let Some(roots) = read(&self.roots).get(package) {
            return roots.iter().any(matches);
        }
        let dir = root_path.join(package);
        let roots = if dir.join("composer.json").is_file()
            && let Ok(mappings) = model.psr4_mappings_for_directory(&dir)
        {
            let test_dir = clean_path(&root_path.join(tests));
            mappings
                .into_iter()
                .map(|m| clean_path(&m.root))
                .filter(|root| clean_within(&test_dir, root))
                .collect()
        } else {
            Vec::new()
        };
        let included = roots.iter().any(matches);
        write(&self.roots).insert(package.to_owned(), roots);
        included
    }
}
