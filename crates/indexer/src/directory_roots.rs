//! Directory links join disjoint physical trees to the workspace. Only
//! discovery and watch registration need to know the physical paths.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use swlsp_uriutil::filepath;

use swlsp_store::internal as paths;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct DirectoryRoot {
    // Sort by target first (parents before children), then by alias.
    pub physical: PathBuf,
    pub workspace: String,
}

impl DirectoryRoot {
    pub fn resolve(path: &str) -> Option<Self> {
        Some(Self {
            physical: filepath::canonicalize(path).ok()?.into(),
            workspace: path.to_owned(),
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DirectoryRoots {
    pub project: DirectoryRoot,
    pub links: BTreeMap<PathBuf, String>,
    project_same_path: bool,
    workspace_links: BTreeSet<PathBuf>,
}

impl DirectoryRoots {
    pub fn new(project: &str) -> Self {
        let project = DirectoryRoot::resolve(project).unwrap_or_else(|| DirectoryRoot {
            physical: paths::clean(project).into(),
            workspace: project.to_owned(),
        });
        let project_same_path = project.physical == Path::new(&project.workspace);
        Self {
            project,
            links: BTreeMap::new(),
            project_same_path,
            workspace_links: BTreeSet::new(),
        }
    }

    /// Admit one level of links at a time. Real directories win and parallel
    /// discovery order cannot affect which alias owns a tree.
    pub fn extend(&mut self, mut candidates: Vec<DirectoryRoot>) -> Vec<DirectoryRoot> {
        candidates.sort_unstable();
        let mut added = Vec::new();
        for link in candidates {
            let target = &link.physical;
            if target.starts_with(&self.project.physical)
                || self.project.physical.starts_with(target)
                || self.owner_relative(target).is_some()
                || self
                    .links
                    .range::<PathBuf, _>(target..)
                    .next()
                    .is_some_and(|(child, _)| child.starts_with(target))
            {
                continue;
            }
            self.workspace_links
                .insert(PathBuf::from(paths::clean(&link.workspace)));
            added.push(link.clone());
            self.links.insert(link.physical, link.workspace);
        }
        added
    }

    /// Whether both root tables watch the same physical trees within `limit`.
    pub fn same_watched_targets(&self, other: &Self, limit: usize) -> bool {
        self.project.physical == other.project.physical
            && self
                .links
                .keys()
                .take(limit)
                .eq(other.links.keys().take(limit))
    }

    /// Whether `path` is a tracked directory link or an ancestor of one.
    pub fn affects_link(&self, path: &str) -> bool {
        if self.workspace_links.is_empty() {
            return false;
        }
        let cleaned = filepath::clean_cow(path);
        let path = Path::new(cleaned.as_ref());
        self.workspace_links
            .range::<Path, _>((std::ops::Bound::Included(path), std::ops::Bound::Unbounded))
            .next()
            .is_some_and(|link| link.starts_with(path))
    }

    /// Path ordering groups a directory with its descendants. Since the
    /// trees are disjoint, only the closest preceding root can own a path.
    fn owner_relative<'a>(&'a self, path: &'a Path) -> Option<(&'a Path, &'a str)> {
        let (root, workspace) = self
            .links
            .range::<Path, _>((std::ops::Bound::Unbounded, std::ops::Bound::Included(path)))
            .next_back()?;
        let relative = path.strip_prefix(root).ok()?;
        Some((relative, workspace.as_str()))
    }

    /// Deletions must still resolve when the file no longer exists.
    pub fn workspace_path(&self, path: &Path) -> Option<String> {
        if let Ok(relative) = path.strip_prefix(&self.project.physical) {
            if self.project_same_path {
                return Some(path.to_str()?.to_owned());
            }
            return join_workspace(&self.project.workspace, relative);
        }
        if self.links.is_empty() {
            return None;
        }
        let (relative, workspace) = self.owner_relative(path)?;
        join_workspace(workspace, relative)
    }
}

fn join_workspace(workspace: &str, relative: &Path) -> Option<String> {
    let relative = relative.to_str()?;
    if relative.is_empty() {
        return Some(paths::clean(workspace));
    }
    let workspace = filepath::clean_cow(workspace);
    let relative = filepath::clean_cow(relative);
    if relative.as_ref() == "." {
        return Some(workspace.into_owned());
    }
    if workspace.as_ref() == "." {
        return Some(relative.into_owned());
    }
    if relative.starts_with("..") {
        return Some(paths::join(&[workspace.as_ref(), relative.as_ref()]));
    }
    let mut out =
        String::with_capacity(workspace.len() + paths::SEPARATOR.len_utf8() + relative.len());
    out.push_str(&workspace);
    if !workspace.ends_with(paths::SEPARATOR) {
        out.push(paths::SEPARATOR);
    }
    out.push_str(&relative);
    Some(out)
}

fn join_physical(root: &Path, relative: &Path) -> PathBuf {
    if relative.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        root.join(relative)
    }
}

/// Maps workspace directories discovered under one root to their physical paths.
pub(crate) fn map_single_root_directories(
    root: &DirectoryRoot,
    dirs: Vec<String>,
    out: &mut HashSet<PathBuf>,
) {
    if root.physical == Path::new(&root.workspace) {
        out.extend(dirs.into_iter().map(PathBuf::from));
        return;
    }
    let workspace = Path::new(&root.workspace);
    for dir in dirs {
        if let Ok(relative) = Path::new(&dir).strip_prefix(workspace) {
            out.insert(join_physical(&root.physical, relative));
        }
    }
}

/// Maps workspace directories discovered across pairwise-disjoint link roots
/// in one round, grouped by each root's physical path.
pub(crate) fn map_link_round_directories(
    roots: &[DirectoryRoot],
    dirs: Vec<String>,
    by_root: &mut HashMap<PathBuf, Vec<PathBuf>>,
) {
    let mut sorted: Vec<(&Path, &Path)> = roots
        .iter()
        .map(|root| (Path::new(root.workspace.as_str()), root.physical.as_path()))
        .collect();
    sorted.sort_unstable_by(|left, right| left.0.cmp(right.0));
    for dir in dirs {
        let path = Path::new(&dir);
        let index = sorted.partition_point(|(workspace, _)| *workspace <= path);
        let Some(&(workspace, physical)) = index.checked_sub(1).and_then(|i| sorted.get(i)) else {
            continue;
        };
        if let Ok(relative) = path.strip_prefix(workspace) {
            by_root
                .entry(physical.to_path_buf())
                .or_default()
                .push(join_physical(physical, relative));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_only_disjoint_trees_even_with_shared_name_prefixes() {
        let folder = tempfile::tempdir().unwrap();
        let base = PathBuf::from(filepath::canonicalize(folder.path().to_str().unwrap()).unwrap());
        let project = base.join("workspace");
        let mut roots = DirectoryRoots::new(project.to_str().unwrap());
        let link = |target: &str, name: &str| DirectoryRoot {
            physical: base.join(target),
            workspace: project.join(name).to_str().unwrap().to_owned(),
        };
        roots.extend(vec![
            link("pkg/src", "src"),
            link("pkg-extra", "extra"),
            link("pkg", "vendor"),
            link("pkg", "z"),
            link("workspace/local", "alias"),
        ]);
        assert_eq!(roots.links.len(), 2);
        assert!(
            roots
                .extend(vec![link("pkg/child", "child"), link("", "parent")])
                .is_empty()
        );
        for (event, expected) in [
            ("pkg/src/Deleted.php", "vendor/src/Deleted.php"),
            ("pkg-extra/File.php", "extra/File.php"),
            ("workspace/local/Test.php", "local/Test.php"),
            ("pkg", "vendor"),
        ] {
            assert_eq!(
                roots
                    .workspace_path(&base.join(event))
                    .map(|path| paths::clean(&path)),
                Some(paths::clean(project.join(expected).to_str().unwrap())),
            );
        }
        assert!(roots.workspace_path(&base.join("pkg2/file.php")).is_none());
    }

    #[test]
    fn affects_link_matches_links_and_ancestors_without_prefix_collisions() {
        let folder = tempfile::tempdir().unwrap();
        let base = PathBuf::from(filepath::canonicalize(folder.path().to_str().unwrap()).unwrap());
        let project = base.join("workspace");
        let mut roots = DirectoryRoots::new(project.to_str().unwrap());
        assert!(!roots.affects_link(project.to_str().unwrap()));

        roots.extend(vec![
            DirectoryRoot {
                physical: base.join("ext-a"),
                workspace: project
                    .join("custom/plugins/SwagX")
                    .to_str()
                    .unwrap()
                    .to_owned(),
            },
            DirectoryRoot {
                physical: base.join("ext-b"),
                workspace: project.join("vendor").to_str().unwrap().to_owned(),
            },
        ]);

        for path in [
            project.as_path(),
            &project.join("custom"),
            &project.join("custom/plugins"),
            &project.join("custom/plugins/SwagX"),
            &project.join("vendor"),
        ] {
            assert!(
                roots.affects_link(path.to_str().unwrap()),
                "expected link match for {}",
                path.display()
            );
        }
        for path in [
            project.join("custom/plugins/SwagX/src/Foo.php"),
            project.join("custom/plugins/SwagX-extra"),
            project.join("custom/plugins-old"),
            project.join("vendor-bin"),
            project.join("src"),
        ] {
            assert!(
                !roots.affects_link(path.to_str().unwrap()),
                "unexpected link match for {}",
                path.display()
            );
        }
    }

    #[test]
    fn same_watched_targets_ignores_alias_changes_and_links_beyond_limit() {
        let folder = tempfile::tempdir().unwrap();
        let base = PathBuf::from(filepath::canonicalize(folder.path().to_str().unwrap()).unwrap());
        let project = base.join("workspace");
        let link = |target: &str, name: &str| DirectoryRoot {
            physical: base.join(target),
            workspace: project.join(name).to_str().unwrap().to_owned(),
        };

        let mut first = DirectoryRoots::new(project.to_str().unwrap());
        first.extend(vec![link("ext-1", "A"), link("ext-2", "B")]);

        let mut renamed_alias = DirectoryRoots::new(project.to_str().unwrap());
        renamed_alias.extend(vec![link("ext-1", "Z"), link("ext-2", "B")]);
        assert_ne!(first, renamed_alias);
        assert!(first.same_watched_targets(&renamed_alias, 2));

        let mut beyond_limit = DirectoryRoots::new(project.to_str().unwrap());
        beyond_limit.extend(vec![link("ext-1", "A"), link("ext-3", "C")]);
        assert!(first.same_watched_targets(&beyond_limit, 1));
        assert!(!first.same_watched_targets(&beyond_limit, 2));
    }

    #[test]
    fn maps_single_and_disjoint_link_round_directories_to_physical_paths() {
        let folder = tempfile::tempdir().unwrap();
        let base = PathBuf::from(filepath::canonicalize(folder.path().to_str().unwrap()).unwrap());
        let aliased = DirectoryRoot {
            physical: base.join("real-project"),
            workspace: base.join("alias-project").to_str().unwrap().to_owned(),
        };
        let mut single = HashSet::new();
        map_single_root_directories(
            &aliased,
            vec![
                aliased.workspace.clone(),
                PathBuf::from(&aliased.workspace)
                    .join("src/Core")
                    .to_str()
                    .unwrap()
                    .to_owned(),
            ],
            &mut single,
        );
        assert_eq!(
            single,
            HashSet::from([
                base.join("real-project"),
                base.join("real-project/src/Core"),
            ])
        );

        let link_a = DirectoryRoot {
            physical: base.join("ext-a"),
            workspace: base.join("ws/pkg").to_str().unwrap().to_owned(),
        };
        let link_extra = DirectoryRoot {
            physical: base.join("ext-extra"),
            workspace: base.join("ws/pkg-extra").to_str().unwrap().to_owned(),
        };
        let mut by_root = HashMap::new();
        map_link_round_directories(
            &[link_extra.clone(), link_a.clone()],
            vec![
                link_a.workspace.clone(),
                PathBuf::from(&link_a.workspace)
                    .join("src")
                    .to_str()
                    .unwrap()
                    .to_owned(),
                PathBuf::from(&link_extra.workspace)
                    .join("lib")
                    .to_str()
                    .unwrap()
                    .to_owned(),
            ],
            &mut by_root,
        );
        assert_eq!(
            by_root.get(&link_a.physical).cloned().unwrap_or_default(),
            vec![base.join("ext-a"), base.join("ext-a/src")]
        );
        assert_eq!(
            by_root
                .get(&link_extra.physical)
                .cloned()
                .unwrap_or_default(),
            vec![base.join("ext-extra/lib")]
        );
    }
}
