//! Resolve loader roots against published PHP declarations. Keep the small
//! set of classes next to template roots, never a reverse PHP hierarchy.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, RwLock, Weak};

use serde::{Serialize, de::DeserializeOwned};
use swlsp_indexer::{
    CancelToken, DataIndexer, Result, WorkspaceSymbolCatalog, WorkspaceSymbolDocument,
};
use swlsp_php_semantic::{Flags, Snapshot, SymbolKind};

use crate::path::{
    bundle_name_for_root, dir, legacy_bundle_template_name, storefront_dist_relative,
    template_names, to_slash,
};

const ABSTRACT: &str = r"Symfony\Component\HttpKernel\Bundle\AbstractBundle";
const BUNDLE: &str = r"Symfony\Component\HttpKernel\Bundle\Bundle";
const SHOPWARE_BASES: [&str; 2] = [
    r"Shopware\Core\Framework\Bundle",
    r"Shopware\Core\Framework\Plugin",
];

#[derive(Default)]
pub(crate) struct BundleCache(RwLock<Generation>);

struct Generation {
    snapshot: Option<Weak<Snapshot>>,
    templates: u64,
    paths: Arc<[String]>,
    directories: HashSet<String>,
    view_roots: HashSet<String>,
    component_roots: HashSet<String>,
    candidates: BTreeMap<String, Vec<String>>,
    namespaces: Arc<BundleNamespaces>,
}

impl Default for Generation {
    fn default() -> Self {
        Self {
            snapshot: None,
            templates: 0,
            paths: Arc::from([]),
            directories: HashSet::new(),
            view_roots: HashSet::new(),
            component_roots: HashSet::new(),
            candidates: BTreeMap::new(),
            namespaces: Arc::default(),
        }
    }
}

impl BundleCache {
    pub fn clear(&self) {
        *self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Generation::default();
    }

    pub fn get(
        &self,
        snapshot: &Arc<Snapshot>,
        files: &DataIndexer<crate::TwigFile>,
        changed: Option<&[String]>,
    ) -> Result<Arc<BundleNamespaces>> {
        let generation = Arc::downgrade(snapshot);
        let revision = files.revision();
        {
            let state = self
                .0
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if state.templates == revision
                && state
                    .snapshot
                    .as_ref()
                    .is_some_and(|previous| previous.ptr_eq(&generation))
            {
                return Ok(state.namespaces.clone());
            }
        }

        let mut state = self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let same_snapshot = state
            .snapshot
            .as_ref()
            .is_some_and(|previous| previous.ptr_eq(&generation));
        let same_templates = state.snapshot.is_some() && state.templates == revision;
        if same_snapshot && same_templates {
            return Ok(state.namespaces.clone());
        }

        let paths = if same_templates {
            state.paths.clone()
        } else {
            files.get_all_file_paths_view()?
        };
        let same_paths = state.snapshot.is_some()
            && (same_templates
                || Arc::ptr_eq(&state.paths, &paths)
                || state.paths.as_ref() == paths.as_ref());
        let mut same_directories = state.snapshot.is_some();
        let mut same_view_roots = state.snapshot.is_some();
        let mut same_component_roots = state.snapshot.is_some();
        if !same_paths {
            let mut directories = HashSet::new();
            let mut view_roots = HashSet::new();
            let mut component_roots = HashSet::new();
            for path in paths.iter() {
                let normalized = to_slash(path);
                let Some((root, kind)) = loader(&normalized) else {
                    continue;
                };
                if kind == Loader::Views {
                    view_roots.insert(root.to_owned());
                    if normalized
                        .get(root.len()..)
                        .is_some_and(|path| path.starts_with("/Resources/views/components/"))
                    {
                        component_roots.insert(root.to_owned());
                    }
                }
                directories.insert(root.to_owned());
            }
            same_directories &= state.directories == directories;
            same_view_roots &= state.view_roots == view_roots;
            same_component_roots &= state.component_roots == component_roots;
            state.directories = directories;
            state.view_roots = view_roots;
            state.component_roots = component_roots;
            state.paths = paths;
        }

        if same_snapshot && same_directories {
            if !same_view_roots || !same_component_roots {
                // The first or last component template may have changed without
                // a PHP edit. The existing bundle candidates are still current.
                let roots = state.roots(snapshot);
                state.namespaces = Arc::new(BundleNamespaces::new(roots, &state.view_roots));
            } else if !same_paths {
                // Path set changed without altering any root or view-root set:
                // rebuild only the lazy catalog slot on demand.
                state.namespaces = Arc::new(state.namespaces.with_fresh_catalog());
            }
            state.templates = revision;
            return Ok(state.namespaces.clone());
        }

        if let Some(changed) = changed.filter(|_| same_directories) {
            for path in changed {
                if !path.ends_with(".php") || !state.relevant(path) {
                    continue;
                }
                state.candidates.remove(path);
                for class in snapshot.symbols_in(path) {
                    if class.kind == SymbolKind::Class
                        && !class.flags.has(Flags::ABSTRACT)
                        && !class.extends().is_empty()
                    {
                        state
                            .candidates
                            .entry(path.clone())
                            .or_default()
                            .push(class.fully_qualified.to_string());
                    }
                }
            }
        } else {
            let state = &mut *state;
            state.candidates.clear();
            let directories = &state.directories;
            let candidates = &mut state.candidates;
            snapshot.visit_global_class_views(|class| {
                if class.kind() == SymbolKind::Class
                    && !class.flags().has(Flags::ABSTRACT)
                    && is_relevant_path(directories, class.path())
                    && !class.hierarchy_names().1.is_empty()
                {
                    candidates
                        .entry(class.path().to_owned())
                        .or_default()
                        .push(class.fully_qualified().to_owned());
                }
            });
        }

        let roots = state.roots(snapshot);
        if !same_view_roots || state.namespaces.roots != roots {
            state.namespaces = Arc::new(BundleNamespaces::new(roots, &state.view_roots));
        } else if !same_paths {
            state.namespaces = Arc::new(state.namespaces.with_fresh_catalog());
        }
        state.snapshot = Some(generation);
        state.templates = revision;
        Ok(state.namespaces.clone())
    }
}

fn is_relevant_path(directories: &HashSet<String>, path: &str) -> bool {
    if directories.is_empty() {
        return false;
    }
    let normalized = to_slash(path);
    let Some((parent, _)) = normalized.rsplit_once('/') else {
        return false;
    };
    directories.contains(parent)
        || parent
            .rsplit_once('/')
            .is_some_and(|(root, _)| directories.contains(root))
}

#[derive(PartialEq)]
enum BundleKind {
    Symfony,
    Abstract,
    Shopware,
}

/// Classify a loader root and its Shopware conventions in one extends walk.
fn bundle_kind(snapshot: &Snapshot, class: &str) -> Option<BundleKind> {
    let mut stack = vec![class.trim_start_matches('\\').to_owned()];
    let mut visited: Vec<String> = Vec::with_capacity(8);
    let mut kind = None;
    while let Some(current) = stack.pop() {
        let lower = current.to_ascii_lowercase();
        if visited.contains(&lower) {
            continue;
        }
        visited.push(lower);
        if current.eq_ignore_ascii_case(ABSTRACT) {
            return Some(BundleKind::Abstract);
        }
        if SHOPWARE_BASES
            .iter()
            .any(|base| current.eq_ignore_ascii_case(base))
        {
            kind = Some(BundleKind::Shopware);
        } else if current.eq_ignore_ascii_case(BUNDLE) {
            kind.get_or_insert(BundleKind::Symfony);
        }
        snapshot.visit_class_views(&current, |view| {
            let (_, extends, _) = view.hierarchy_names();
            for parent in extends {
                let parent = parent.trim_start_matches('\\');
                if !parent.is_empty() {
                    stack.push(parent.to_owned());
                }
            }
            true
        });
    }
    kind
}

impl Generation {
    fn relevant(&self, path: &str) -> bool {
        is_relevant_path(&self.directories, path)
    }

    fn roots(&self, snapshot: &Snapshot) -> Roots {
        let mut roots = Roots::default();
        for (path, classes) in &self.candidates {
            for class in classes {
                let Some(kind) = bundle_kind(snapshot, class) else {
                    continue;
                };
                let folder = dir(path);
                let root = if kind == BundleKind::Abstract {
                    roots.excluded.insert(folder.clone());
                    dir(&folder)
                } else {
                    folder
                };
                let name = class.rsplit('\\').next().unwrap_or(class);
                if kind == BundleKind::Shopware && self.component_roots.contains(&root) {
                    roots
                        .component_bundles
                        .entry(root.clone())
                        .or_default()
                        .insert(class.clone());
                }
                roots.names.entry(root).or_default().insert(name.to_owned());
            }
        }
        roots
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
struct Roots {
    names: BTreeMap<String, BTreeSet<String>>,
    component_bundles: BTreeMap<String, BTreeSet<String>>,
    excluded: HashSet<String>,
}

/// How a Twig namespace translates to persisted path-derived storage keys.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum FallbackTarget {
    /// Persisted under `@<fallback>/<relative>`.
    Bundle(String),
    /// Persisted under bare `<relative>` (e.g. `templates/`).
    Relative,
}

#[derive(Clone, Default)]
struct NamespaceRule {
    /// Additional storage targets to query when looking up this namespace.
    targets: BTreeSet<FallbackTarget>,
    /// Whether stored records under this namespace may belong to an overridden
    /// or excluded root and therefore must be filtered through `self.names()`.
    filter: bool,
}

#[derive(Default)]
pub(crate) struct BundleNamespaces {
    roots: Roots,
    views: HashSet<String>,
    /// Per-namespace lookup translation table (sized by bundle count, not template count).
    rules: HashMap<String, NamespaceRule>,
    catalog: std::sync::OnceLock<Vec<String>>,
}

#[derive(PartialEq)]
enum Loader {
    Views,
    Dist,
    Templates,
}

fn loader(path: &str) -> Option<(&str, Loader)> {
    if let Some((root, _)) = path.rsplit_once("/Resources/views/") {
        return Some((root, Loader::Views));
    }
    if let Some((root, _)) = path.rsplit_once("/Resources/app/storefront/dist/") {
        return Some((root, Loader::Dist));
    }
    path.rsplit_once("/templates/")
        .map(|(root, _)| (root, Loader::Templates))
}

/// Splits `@Ns/rel`, `Ns::file`, or `Ns:dir:file` into `(namespace, relative_path)`.
fn split_namespaced_template(name: &str) -> Option<(&str, std::borrow::Cow<'_, str>)> {
    if let Some(rest) = name.strip_prefix('@') {
        let (ns, relative) = rest.split_once('/')?;
        if ns.is_empty() || relative.is_empty() {
            return None;
        }
        return Some((ns, std::borrow::Cow::Borrowed(relative)));
    }
    let (ns, rest) = name.split_once(':')?;
    let (directory, file) = rest.split_once(':')?;
    if ns.is_empty() || file.is_empty() {
        return None;
    }
    if directory.is_empty() {
        Some((ns, std::borrow::Cow::Borrowed(file)))
    } else {
        Some((ns, std::borrow::Cow::Owned(format!("{directory}/{file}"))))
    }
}

impl BundleNamespaces {
    fn new(roots: Roots, view_roots: &HashSet<String>) -> Self {
        let mut result = Self {
            roots,
            ..Self::default()
        };
        if result.roots.names.is_empty() && result.roots.excluded.is_empty() {
            return result;
        }
        for root in result.roots.names.keys() {
            if view_roots.contains(root) {
                result.views.insert(root.clone());
            }
        }

        // Build O(#bundles) namespace rules instead of O(#templates) key maps.
        for root in &result.roots.excluded {
            let fallback = bundle_name_for_root(root);
            if !fallback.is_empty() && fallback != "unknown" {
                result.rules.entry(fallback).or_default().filter = true;
            }
        }
        let owned: Vec<(String, String)> = result
            .roots
            .names
            .iter()
            .filter_map(|(root, names)| {
                if names.len() == 1 {
                    Some((root.clone(), names.first()?.clone()))
                } else {
                    None
                }
            })
            .collect();
        for (root, raw) in owned {
            let short = raw.strip_suffix("Bundle").unwrap_or(&raw);
            let fallback = bundle_name_for_root(&root);
            let has_views = result.views.contains(&root);
            let target = if !fallback.is_empty() && fallback != "unknown" {
                FallbackTarget::Bundle(fallback.clone())
            } else {
                FallbackTarget::Relative
            };

            // Views and dist paths under `root` are stored under `@<fallback>/...`.
            if short != fallback {
                let rule = result.rules.entry(short.to_owned()).or_default();
                rule.targets.insert(target.clone());
                rule.filter = true;
            }
            if raw != short && raw != fallback {
                let rule = result.rules.entry(raw.clone()).or_default();
                rule.targets.insert(target.clone());
                rule.filter = true;
            }
            // When `templates/` is active (no `Resources/views/`), `@<short>/...`
            // and `<short>:...` resolve to files stored under bare `<relative>`.
            if !has_views {
                let rule = result.rules.entry(short.to_owned()).or_default();
                rule.targets.insert(FallbackTarget::Relative);
                rule.filter = true;
            }
            // If `fallback` differs from the active namespaces (or dist omits `short`),
            // stored `@<fallback>/...` entries must be filtered through `self.names()`.
            if !fallback.is_empty()
                && fallback != "unknown"
                && (fallback != raw || (fallback == raw && short != raw))
            {
                result.rules.entry(fallback).or_default().filter = true;
            }
        }
        result
    }

    fn with_fresh_catalog(&self) -> Self {
        Self {
            roots: self.roots.clone(),
            views: self.views.clone(),
            rules: self.rules.clone(),
            catalog: std::sync::OnceLock::new(),
        }
    }

    pub fn refresh_symbols(
        &self,
        cancel: &CancelToken,
        catalog: &WorkspaceSymbolCatalog,
        files: &DataIndexer<crate::TwigFile>,
        previous: Option<&Self>,
        changed: Option<&[String]>,
    ) -> Result<()> {
        if let (Some(previous), Some(changed)) = (previous, changed) {
            return self.refresh_symbols_incremental(cancel, catalog, files, previous, changed);
        }
        let paths = files.get_all_file_paths_view()?;
        let paths: Vec<_> = paths
            .iter()
            .map(String::as_str)
            .filter(|path| path.ends_with(".twig"))
            .collect();
        // Recover the actual persisted names on startup, including after an
        // interrupted scan.
        let persisted = catalog.domain_names("twig.template", &paths)?;
        let mut documents = Vec::new();
        for path in paths {
            cancel.check()?;
            let mut names = self.names(path);
            names.sort();
            let old = persisted.get(path);
            if old.map(Vec::as_slice) != Some(names.as_slice()) {
                documents.push(WorkspaceSymbolDocument {
                    path: path.to_owned(),
                    symbols: names
                        .into_iter()
                        .map(|name| crate::indexer::template_symbol(path, name))
                        .collect(),
                });
            }
        }
        catalog.replace_domain(cancel, "twig.template", &documents)
    }

    fn refresh_symbols_incremental(
        &self,
        cancel: &CancelToken,
        catalog: &WorkspaceSymbolCatalog,
        files: &DataIndexer<crate::TwigFile>,
        previous: &Self,
        changed: &[String],
    ) -> Result<()> {
        let changed_roots = self.changed_roots(previous);
        let mut documents = Vec::new();
        if changed_roots.is_empty() {
            let mut seen = HashSet::new();
            for path in changed {
                if !path.ends_with(".twig") || !seen.insert(path.as_str()) {
                    continue;
                }
                cancel.check()?;
                let Some(mut names) = self.overrides(path) else {
                    continue;
                };
                if files.get_all_keys_by_path(path)?.is_empty() {
                    continue;
                }
                names.sort();
                let mut old = template_names(path);
                old.sort();
                if names != old {
                    documents.push(WorkspaceSymbolDocument {
                        path: path.clone(),
                        symbols: names
                            .into_iter()
                            .map(|name| crate::indexer::template_symbol(path, name))
                            .collect(),
                    });
                }
            }
            return catalog.replace_domain(cancel, "twig.template", &documents);
        }

        let changed_set: HashSet<&str> = changed.iter().map(String::as_str).collect();
        let paths = files.get_all_file_paths_view()?;
        for path in paths.iter() {
            if !path.ends_with(".twig") {
                continue;
            }
            let is_changed = changed_set.contains(path.as_str());
            if !is_changed
                && !loader(&to_slash(path)).is_some_and(|(root, _)| changed_roots.contains(root))
            {
                continue;
            }
            cancel.check()?;
            let mut names = self.names(path);
            names.sort();
            let mut old = if is_changed {
                template_names(path)
            } else {
                previous.names(path)
            };
            old.sort();
            if names != old {
                documents.push(WorkspaceSymbolDocument {
                    path: path.clone(),
                    symbols: names
                        .into_iter()
                        .map(|name| crate::indexer::template_symbol(path, name))
                        .collect(),
                });
            }
        }
        catalog.replace_domain(cancel, "twig.template", &documents)
    }

    fn changed_roots<'a>(&'a self, previous: &'a Self) -> HashSet<&'a str> {
        let mut changed = HashSet::new();
        for root in self
            .roots
            .names
            .keys()
            .chain(previous.roots.names.keys())
            .map(String::as_str)
        {
            if self.owner(root) != previous.owner(root) {
                changed.insert(root);
            }
        }
        for root in self
            .roots
            .excluded
            .symmetric_difference(&previous.roots.excluded)
        {
            changed.insert(root.as_str());
        }
        for root in self.views.symmetric_difference(&previous.views) {
            changed.insert(root.as_str());
        }
        changed
    }

    pub fn catalog(&self, files: &DataIndexer<crate::TwigFile>) -> Result<Vec<String>> {
        if self.rules.is_empty() {
            return files.get_all_keys();
        }
        let paths = files.get_all_file_paths_view()?;
        Ok(self
            .catalog
            .get_or_init(|| {
                let mut names: Vec<_> = paths.iter().flat_map(|path| self.names(path)).collect();
                names.sort_unstable();
                names.dedup();
                names
            })
            .clone())
    }

    /// Filter the sorted template catalog by a literal prefix without cloning
    /// the full template list when the namespace catalog is cached.
    pub fn matching_catalog(
        &self,
        files: &DataIndexer<crate::TwigFile>,
        prefix: &str,
        mut predicate: impl FnMut(&str) -> bool,
    ) -> Result<Vec<String>> {
        if self.rules.is_empty() {
            let keys = files.get_all_keys_view()?;
            let start = keys.partition_point(|key| key.as_str() < prefix);
            return Ok(keys[start..]
                .iter()
                .take_while(|key| key.starts_with(prefix))
                .filter(|key| predicate(key))
                .cloned()
                .collect());
        }
        let paths = files.get_all_file_paths_view()?;
        let names = self.catalog.get_or_init(|| {
            let mut names: Vec<_> = paths.iter().flat_map(|path| self.names(path)).collect();
            names.sort_unstable();
            names.dedup();
            names
        });
        let start = names.partition_point(|name| name.as_str() < prefix);
        let mut result = Vec::new();
        for name in &names[start..] {
            if !name.starts_with(prefix) {
                break;
            }
            if predicate(name) {
                result.push(name.clone());
            }
        }
        Ok(result)
    }

    fn owner(&self, root: &str) -> Option<&str> {
        let names = self.roots.names.get(root)?;
        if names.len() == 1 {
            names.first().map(String::as_str)
        } else {
            None
        }
    }

    pub fn component_bundles(&self) -> impl Iterator<Item = (&str, &str)> {
        self.roots
            .component_bundles
            .iter()
            .filter_map(|(root, classes)| {
                if classes.len() != 1 {
                    return None;
                }
                Some((self.owner(root)?, classes.first()?.as_str()))
            })
    }

    pub fn namespace(&self, path: &str) -> Option<&str> {
        let normalized = to_slash(path);
        let (root, kind) = loader(&normalized)?;
        let raw = self.owner(root)?;
        match kind {
            Loader::Dist => Some(raw),
            Loader::Templates if self.views.contains(root) => None,
            _ => Some(raw.strip_suffix("Bundle").unwrap_or(raw)),
        }
    }

    fn overrides(&self, path: &str) -> Option<Vec<String>> {
        let normalized = to_slash(path);
        let (root, kind) = loader(&normalized)?;
        let Some(raw) = self.owner(root) else {
            if !self.roots.excluded.contains(root) {
                return None;
            }
            return Some(crate::path::template_names_with_bundle(path, Some("")));
        };
        let short = raw.strip_suffix("Bundle").unwrap_or(raw);
        match kind {
            Loader::Dist => Some(vec![format!(
                "@{raw}/{}",
                storefront_dist_relative(&normalized)?
            )]),
            Loader::Views => {
                // Shopware registers the raw name. Symfony additionally
                // registers the shortened namespace for views only.
                let mut names = crate::path::template_names_with_bundle(path, Some(short));
                let relative = normalized.rsplit_once("/Resources/views/")?.1;
                if short != raw {
                    names.push(format!("@{raw}/{relative}"));
                    names.push(legacy_bundle_template_name(raw, relative));
                }
                Some(names)
            }
            Loader::Templates if !self.views.contains(root) => {
                let relative = normalized.rsplit_once("/templates/")?.1;
                Some(vec![
                    relative.to_owned(),
                    format!("@{short}/{relative}"),
                    legacy_bundle_template_name(short, relative),
                ])
            }
            Loader::Templates => None,
        }
    }

    pub fn names(&self, path: &str) -> Vec<String> {
        self.overrides(path).unwrap_or_else(|| template_names(path))
    }

    pub fn lookup<T>(
        &self,
        repository: &DataIndexer<T>,
        name: &str,
        path: impl Fn(&T) -> &str,
    ) -> Result<Vec<T>>
    where
        T: Serialize + DeserializeOwned + Clone + Send + Sync + 'static,
    {
        let mut values = repository.get_values(name)?;
        if self.rules.is_empty() {
            return Ok(values);
        }
        let Some((namespace, relative)) = split_namespaced_template(name) else {
            return Ok(values);
        };
        let Some(rule) = self.rules.get(namespace) else {
            return Ok(values);
        };
        for target in &rule.targets {
            match target {
                FallbackTarget::Bundle(fallback) => {
                    let key = format!("@{fallback}/{relative}");
                    if key != name {
                        values.extend(repository.get_values(&key)?);
                    }
                }
                FallbackTarget::Relative => {
                    if relative.as_ref() != name {
                        values.extend(repository.get_values(&relative)?);
                    }
                }
            }
        }
        if rule.filter || !rule.targets.is_empty() {
            values.retain(|value| self.names(path(value)).iter().any(|alias| alias == name));
            values.sort_by(|a, b| path(a).cmp(path(b)));
            values.dedup_by(|a, b| path(a) == path(b));
        }
        Ok(values)
    }
}
