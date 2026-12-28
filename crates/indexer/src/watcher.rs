//! The scanner's filesystem watcher, the only source of index events.
//!
//! Linux and other inotify/kqueue platforms watch each entered directory
//! non-recursively, so skipped trees such as `node_modules` never consume
//! watch descriptors. macOS (FSEvents) and Windows watch each root
//! recursively and filter events by path. Events are debounced and then
//! applied as one indexing and one removal operation; PHAR archive changes
//! and dropped-event notifications trigger a full reconciliation.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use notify::event::{EventKind, ModifyKind, RenameMode};
use notify::{RecursiveMode, Watcher};

use crate::directory_roots::DirectoryRoots;
use crate::phar_sources::is_phar_archive_path;
use crate::scanner::Inner;
use swlsp_store::internal as paths;
use swlsp_store::internal::lock;
use swlsp_store::{CancelToken, Error, Result, ResultExt};

const WATCHER_DEBOUNCE: Duration = Duration::from_millis(200);
pub(crate) const MAX_LINKED_WATCHES: usize = 128;
const POLL_INTERVAL: Duration = Duration::from_millis(50);
pub(crate) const RECURSIVE: bool = cfg!(any(target_os = "macos", target_os = "windows"));

pub(crate) struct WatchState {
    roots: DirectoryRoots,
    /// Pre-discovered physical directories from the latest `discover_files`
    /// run on non-recursive platforms, consumed when the watcher starts.
    discovered_dirs: Option<HashSet<PathBuf>>,
    handle: Option<WatcherHandle>,
}

impl WatchState {
    pub fn new(project: &str) -> Self {
        Self {
            roots: DirectoryRoots::new(project),
            discovered_dirs: None,
            handle: None,
        }
    }

    /// Install watches before publishing the newly indexed files. An edit
    /// immediately after a reindex must already reach the new checkout.
    pub fn set_roots(
        &mut self,
        scanner: &Inner,
        roots: DirectoryRoots,
        discovered_dirs: Option<HashSet<PathBuf>>,
    ) {
        let Some(handle) = &mut self.handle else {
            self.roots = roots;
            self.discovered_dirs = discovered_dirs;
            return;
        };
        if RECURSIVE {
            if !self.roots.same_watched_targets(&roots, MAX_LINKED_WATCHES) {
                sync_recursive_watches(handle, &roots);
            }
        } else {
            if roots.links.len() > MAX_LINKED_WATCHES
                && !self.roots.same_watched_targets(&roots, MAX_LINKED_WATCHES)
            {
                log_watch_limit();
            }
            let desired =
                discovered_dirs.unwrap_or_else(|| collect_non_recursive_dirs(scanner, &roots));
            sync_non_recursive_watches(handle, desired);
        }
        self.roots = roots;
    }
}

struct WatcherHandle {
    watcher: notify::RecommendedWatcher,
    sender: Sender<Event>,
    watched_roots: BTreeSet<PathBuf>,
    /// Ordered, so that a directory precedes everything below it.
    watched_dirs: BTreeSet<PathBuf>,
    cancel: CancelToken,
    thread: JoinHandle<()>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Create,
    Write,
    Remove,
    /// The platform could not say what happened; the path is classified by
    /// its current state.
    Any,
}

pub(crate) fn start(scanner: &Arc<Inner>) -> Result<()> {
    let mut slot = lock(&scanner.watcher);
    if slot.handle.is_some() {
        return Err(Error::msg("file watcher is already running"));
    }
    let (sender, events) = crossbeam_channel::unbounded();
    let (watcher, watched_roots, watched_dirs) = if RECURSIVE {
        let (watcher, watched_roots) = watch_roots_recursive(&slot.roots, sender.clone())?;
        (watcher, watched_roots, BTreeSet::new())
    } else {
        let pre_discovered = slot.discovered_dirs.take();
        let (watcher, watched_dirs) =
            watch_roots_non_recursive(scanner, &slot.roots, pre_discovered, sender.clone())?;
        (watcher, BTreeSet::new(), watched_dirs)
    };
    let cancel = CancelToken::new();
    let state = WatchLoop {
        scanner: scanner.clone(),
        events,
        cancel: cancel.clone(),
        adds: HashSet::new(),
        removes: HashSet::new(),
        full_scan: false,
    };
    let thread = std::thread::Builder::new()
        .name("shopware-lsp-watcher".into())
        .spawn(move || state.run())
        .context("start file watcher")?;
    slot.handle = Some(WatcherHandle {
        watcher,
        sender,
        watched_roots,
        watched_dirs,
        cancel,
        thread,
    });
    Ok(())
}

pub(crate) fn stop(scanner: &Inner) {
    let handle = lock(&scanner.watcher).handle.take();
    if let Some(handle) = handle {
        handle.cancel.cancel();
        let _ = handle.thread.join();
    }
}

type Event = notify::Result<notify::Event>;

fn log_watch_limit() {
    log::warn!(
        "Watching the first {MAX_LINKED_WATCHES} linked directories. Reindex to refresh the others."
    );
}

fn new_notify_watcher(sender: Sender<Event>) -> Result<notify::RecommendedWatcher> {
    notify::recommended_watcher(move |event| {
        let _ = sender.send(event);
    })
    .map_err(Error::other)
    .context("create file watcher")
}

fn recursive_targets(roots: &DirectoryRoots) -> BTreeSet<PathBuf> {
    let mut targets = BTreeSet::new();
    targets.insert(roots.project.physical.clone());
    targets.extend(roots.links.keys().take(MAX_LINKED_WATCHES).cloned());
    targets
}

fn workspace_label<'a>(roots: &'a DirectoryRoots, target: &'a Path) -> &'a str {
    if target == roots.project.physical {
        &roots.project.workspace
    } else {
        roots
            .links
            .get(target)
            .map(String::as_str)
            .unwrap_or_else(|| target.to_str().unwrap_or_default())
    }
}

/// Register physical trees on one recursive watcher. Batch registration so
/// FSEvents starts one stream even with many linked plugin checkouts.
fn watch_roots_recursive(
    roots: &DirectoryRoots,
    sender: Sender<Event>,
) -> Result<(notify::RecommendedWatcher, BTreeSet<PathBuf>)> {
    let mut watcher = new_notify_watcher(sender)?;
    if roots.links.len() > MAX_LINKED_WATCHES {
        log_watch_limit();
    }
    let mut watched_roots = BTreeSet::new();
    let mut paths = watcher.paths_mut();
    paths
        .add(&roots.project.physical, RecursiveMode::Recursive)
        .map_err(Error::other)
        .context("watch workspace")?;
    watched_roots.insert(roots.project.physical.clone());
    for (target, workspace) in roots.links.iter().take(MAX_LINKED_WATCHES) {
        match paths.add(target, RecursiveMode::Recursive) {
            Ok(()) => {
                watched_roots.insert(target.clone());
            }
            Err(error) => log::warn!("Cannot watch {workspace}: {error}"),
        }
    }
    paths
        .commit()
        .map_err(Error::other)
        .context("start workspace watches")?;
    Ok((watcher, watched_roots))
}

/// Apply only added/removed recursive roots in place so unchanged watches stay
/// active and FSEvents commits one stream update.
fn sync_recursive_watches(handle: &mut WatcherHandle, roots: &DirectoryRoots) {
    if roots.links.len() > MAX_LINKED_WATCHES {
        log_watch_limit();
    }
    let desired = recursive_targets(roots);
    if handle.watched_roots == desired {
        return;
    }
    let to_remove: Vec<PathBuf> = handle.watched_roots.difference(&desired).cloned().collect();
    let to_add: Vec<(&PathBuf, &str)> = desired
        .difference(&handle.watched_roots)
        .map(|target| (target, workspace_label(roots, target)))
        .collect();
    let mut next_watched = handle.watched_roots.clone();
    let mut remove_failed = false;
    let update = {
        let mut paths = handle.watcher.paths_mut();
        for old in &to_remove {
            match paths.remove(old) {
                Ok(()) => {
                    next_watched.remove(old);
                }
                Err(error) if matches!(error.kind, notify::ErrorKind::WatchNotFound) => {
                    next_watched.remove(old);
                }
                Err(error) => {
                    log::debug!("Could not unwatch {}: {error}", old.display());
                    remove_failed = true;
                }
            }
        }
        for &(target, workspace) in &to_add {
            match paths.add(target, RecursiveMode::Recursive) {
                Ok(()) => {
                    next_watched.insert(target.clone());
                }
                Err(error) => log::warn!("Cannot watch {workspace}: {error}"),
            }
        }
        paths.commit()
    };
    if !remove_failed && update.is_ok() {
        handle.watched_roots = next_watched;
        return;
    }
    if let Err(error) = update {
        log::warn!("Error updating workspace watches, recreating watcher: {error}");
    }
    match watch_roots_recursive(roots, handle.sender.clone()) {
        Ok((watcher, watched_roots)) => {
            handle.watcher = watcher;
            handle.watched_roots = watched_roots;
        }
        Err(rebuild_error) => {
            log::warn!("Error recreating workspace watches: {rebuild_error}");
        }
    }
}

/// Register non-recursive directory watches, reusing the parallel scan's
/// discovered directory set when available so startup skips a second walk.
fn watch_roots_non_recursive(
    scanner: &Inner,
    roots: &DirectoryRoots,
    pre_discovered: Option<HashSet<PathBuf>>,
    sender: Sender<Event>,
) -> Result<(notify::RecommendedWatcher, BTreeSet<PathBuf>)> {
    let mut watcher = new_notify_watcher(sender)?;
    if roots.links.len() > MAX_LINKED_WATCHES {
        log_watch_limit();
    }
    let mut watched_dirs = BTreeSet::new();
    if let Some(dirs) = pre_discovered {
        watcher
            .watch(&roots.project.physical, RecursiveMode::NonRecursive)
            .map_err(Error::other)
            .with_context(|| format!("watch directory {}", roots.project.workspace))?;
        watched_dirs.insert(roots.project.physical.clone());
        for dir in dirs {
            if watched_dirs.contains(&dir) {
                continue;
            }
            match watcher.watch(&dir, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    watched_dirs.insert(dir);
                }
                Err(error) => log::warn!("Cannot watch directory {}: {error}", dir.display()),
            }
        }
    } else {
        visit_directory(
            scanner,
            Some((&mut watcher, &mut watched_dirs)),
            &roots.project.physical,
            &roots.project.workspace,
            None,
        )?;
        for (target, workspace) in roots.links.iter().take(MAX_LINKED_WATCHES) {
            if let Err(error) = visit_directory(
                scanner,
                Some((&mut watcher, &mut watched_dirs)),
                target,
                workspace,
                None,
            ) {
                log::warn!("Cannot watch {workspace}: {error}");
            }
        }
    }
    Ok((watcher, watched_dirs))
}

fn collect_non_recursive_dirs(scanner: &Inner, roots: &DirectoryRoots) -> HashSet<PathBuf> {
    let mut dirs = HashSet::new();
    collect_enterable_dirs(
        scanner,
        &roots.project.physical,
        &roots.project.workspace,
        &mut dirs,
    );
    for (target, workspace) in roots.links.iter().take(MAX_LINKED_WATCHES) {
        collect_enterable_dirs(scanner, target, workspace, &mut dirs);
    }
    dirs
}

fn collect_enterable_dirs(
    scanner: &Inner,
    physical: &Path,
    workspace: &str,
    out: &mut HashSet<PathBuf>,
) {
    let root_logical = paths::clean(workspace);
    if !scanner.should_enter_directory(&root_logical) {
        return;
    }
    let mut stack = vec![(PathBuf::from(physical), root_logical)];
    let mut path_buf = String::new();
    while let Some((directory, logical)) = stack.pop() {
        out.insert(directory.clone());
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        prepare_child_prefix(&mut path_buf, &logical);
        let prefix_len = path_buf.len();
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if !kind.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            path_buf.truncate(prefix_len);
            path_buf.push_str(name);
            if scanner.should_enter_directory(&path_buf) {
                stack.push((entry.path(), path_buf.clone()));
            }
        }
    }
}

/// Diff non-recursive directory watches in place, unwatching removed
/// directories first so descriptor usage never spikes to 2x during updates.
fn sync_non_recursive_watches(handle: &mut WatcherHandle, desired: HashSet<PathBuf>) {
    let desired: BTreeSet<PathBuf> = desired.into_iter().collect();
    if handle.watched_dirs == desired {
        return;
    }
    let to_remove: Vec<PathBuf> = handle.watched_dirs.difference(&desired).cloned().collect();
    for old in &to_remove {
        if let Err(error) = handle.watcher.unwatch(old) {
            log::debug!("Could not unwatch {}: {error}", old.display());
        }
        handle.watched_dirs.remove(old);
    }
    for new_dir in desired {
        if handle.watched_dirs.contains(&new_dir) {
            continue;
        }
        match handle.watcher.watch(&new_dir, RecursiveMode::NonRecursive) {
            Ok(()) => {
                handle.watched_dirs.insert(new_dir);
            }
            Err(error) => log::warn!("Cannot watch directory {}: {error}", new_dir.display()),
        }
    }
}

/// Forget the watches of a directory that is gone. The system drops them with
/// the directory, so one created at the same path needs a watch of its own.
fn forget_directory(handle: &mut WatcherHandle, directory: &Path) {
    if !handle.watched_dirs.contains(directory) {
        return;
    }
    let gone: Vec<PathBuf> = handle
        .watched_dirs
        .range(directory.to_path_buf()..)
        .take_while(|watched| watched.starts_with(directory))
        .cloned()
        .collect();
    for old in gone {
        // A directory that was moved away still has its watch.
        if let Err(error) = handle.watcher.unwatch(&old) {
            log::debug!("Could not unwatch {}: {error}", old.display());
        }
        handle.watched_dirs.remove(&old);
    }
}

fn prepare_child_prefix(buffer: &mut String, directory: &str) {
    buffer.clear();
    buffer.push_str(directory);
    if !buffer.ends_with(paths::SEPARATOR) {
        buffer.push(paths::SEPARATOR);
    }
}

/// Install non-recursive watches and/or collect files that predate a new
/// directory's watch. Returns `Ok(true)` immediately if an enterable directory
/// symlink is found so the scanner can run its owner selection pass.
fn visit_directory(
    scanner: &Inner,
    mut watcher: Option<(&mut notify::RecommendedWatcher, &mut BTreeSet<PathBuf>)>,
    physical: &Path,
    workspace: &str,
    mut pending: Option<&mut HashSet<String>>,
) -> Result<bool> {
    let root_logical = paths::clean(workspace);
    if !scanner.should_enter_directory(&root_logical) {
        return Ok(false);
    }
    let mut stack = vec![(PathBuf::from(physical), root_logical)];
    let mut path_buf = String::new();
    while let Some((directory, logical)) = stack.pop() {
        if let Some((watcher, watched_dirs)) = watcher.as_mut()
            && !watched_dirs.contains(&directory)
        {
            watcher
                .watch(&directory, RecursiveMode::NonRecursive)
                .map_err(Error::other)
                .with_context(|| format!("watch directory {logical}"))?;
            watched_dirs.insert(directory.clone());
        }
        let entries = std::fs::read_dir(&directory)
            .with_context(|| format!("access watch path {logical}"))?;
        prepare_child_prefix(&mut path_buf, &logical);
        let prefix_len = path_buf.len();
        for entry in entries {
            let entry = entry.with_context(|| format!("access watch path {logical}"))?;
            let kind = entry.file_type()?;
            let is_dir = kind.is_dir();
            if !is_dir && pending.is_none() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            path_buf.truncate(prefix_len);
            path_buf.push_str(name);
            if is_dir {
                if scanner.should_enter_directory(&path_buf) {
                    stack.push((entry.path(), path_buf.clone()));
                }
            } else if let Some(pending) = pending.as_deref_mut() {
                if kind.is_symlink() {
                    let (enter_dir, index_path) = scanner.path_relevance(&path_buf);
                    if !enter_dir && !index_path {
                        continue;
                    }
                    let Ok(target) = std::fs::metadata(&path_buf) else {
                        continue;
                    };
                    if target.is_dir() {
                        if enter_dir {
                            return Ok(true);
                        }
                    } else if index_path {
                        pending.insert(path_buf.clone());
                    }
                } else if scanner.should_index_path(&path_buf) {
                    pending.insert(path_buf.clone());
                }
            }
        }
    }
    Ok(false)
}

struct WatchLoop {
    scanner: Arc<Inner>,
    events: Receiver<Event>,
    cancel: CancelToken,
    adds: HashSet<String>,
    removes: HashSet<String>,
    full_scan: bool,
}

impl WatchLoop {
    fn run(mut self) {
        let mut deadline: Option<Instant> = None;
        loop {
            if self.cancel.is_cancelled() {
                return;
            }
            let timeout = deadline.map_or(POLL_INTERVAL, |deadline| {
                deadline
                    .saturating_duration_since(Instant::now())
                    .min(POLL_INTERVAL)
            });
            match self.events.recv_timeout(timeout) {
                Ok(Ok(event)) => {
                    if self.record(event) {
                        deadline = Some(Instant::now() + WATCHER_DEBOUNCE);
                    }
                }
                Ok(Err(error)) => log::warn!("File watcher error: {error}"),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                deadline = None;
                self.process();
            }
        }
    }

    fn record(&mut self, event: notify::Event) -> bool {
        if event.need_rescan() {
            self.full_scan = true;
            return true;
        }
        if matches!(
            event.kind,
            EventKind::Modify(ModifyKind::Metadata(_)) | EventKind::Access(_)
        ) || event.paths.is_empty()
        {
            return false;
        }
        if !RECURSIVE {
            self.forget_removed_directories(&event);
        }
        if self.full_scan {
            return self.event_affects_workspace(&event.paths);
        }
        let rename_both = matches!(
            event.kind,
            EventKind::Modify(ModifyKind::Name(RenameMode::Both))
        );
        let base_op = match event.kind {
            EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
                Operation::Create
            }
            EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                Operation::Remove
            }
            EventKind::Modify(ModifyKind::Name(_)) | EventKind::Any | EventKind::Other => {
                Operation::Any
            }
            EventKind::Modify(_) => Operation::Write,
            EventKind::Access(_) => return false,
        };
        let mut changed = false;
        for (index, physical) in event.paths.into_iter().enumerate() {
            let operation = if rename_both {
                if index == 0 {
                    Operation::Remove
                } else {
                    Operation::Create
                }
            } else {
                base_op
            };
            let mapped = {
                let state = lock(&self.scanner.watcher);
                state.roots.workspace_path(&physical).map(|workspace| {
                    let affects_link = state.roots.affects_link(&workspace);
                    (workspace, affects_link)
                })
            };
            let Some((workspace, affects_link)) = mapped else {
                continue;
            };
            changed |= self.record_path(workspace, &physical, operation, affects_link);
            if self.full_scan {
                return true;
            }
        }
        changed
    }

    fn forget_removed_directories(&self, event: &notify::Event) {
        let gone = match event.kind {
            EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                &event.paths[..]
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => &event.paths[..1],
            _ => return,
        };
        if let Some(handle) = &mut lock(&self.scanner.watcher).handle {
            for directory in gone {
                forget_directory(handle, directory);
            }
        }
    }

    /// Cheap in-memory debounce check used once a full scan is already queued,
    /// avoiding syscalls, directory walks and database queries whose results
    /// `process` would discard.
    fn event_affects_workspace(&self, paths: &[PathBuf]) -> bool {
        let state = lock(&self.scanner.watcher);
        paths.iter().any(|physical| {
            let Some(workspace) = state.roots.workspace_path(physical) else {
                return false;
            };
            if state.roots.affects_link(&workspace)
                || (is_phar_archive_path(&workspace)
                    && !self.scanner.is_explicitly_excluded(&workspace, false))
            {
                return true;
            }
            let (enter_dir, index_path) = self.scanner.path_relevance(&workspace);
            enter_dir || index_path
        })
    }

    fn record_path(
        &mut self,
        path: String,
        physical: &Path,
        operation: Operation,
        affects_link: bool,
    ) -> bool {
        if is_phar_archive_path(&path) && !self.scanner.is_explicitly_excluded(&path, false) {
            // An archive update can add, modify and remove thousands of
            // logical sources; a workspace scan refreshes them atomically.
            self.full_scan = true;
            return true;
        }
        if affects_link && operation == Operation::Remove {
            self.full_scan = true;
            return true;
        }
        let (enter_dir, index_path) = self.scanner.path_relevance(&path);
        if !affects_link && !enter_dir && !index_path {
            return false;
        }
        let metadata = std::fs::symlink_metadata(&path);
        let exists = metadata.is_ok();
        let symlink = metadata.as_ref().is_ok_and(|info| info.is_symlink());
        // An atomic rename may replace a live link with a dangling one.
        // Its directory entry still exists, but its old files must go.
        if affects_link && (!exists || symlink) {
            self.full_scan = true;
            return true;
        }
        if let Ok(metadata) = &metadata {
            if symlink {
                match std::fs::metadata(&path) {
                    Ok(target) if target.is_dir() => {
                        if enter_dir {
                            self.full_scan = true;
                            return true;
                        }
                        return false;
                    }
                    Ok(_) => {}
                    Err(_) => {
                        // A dangling file symlink: drop it if previously indexed.
                        if index_path
                            && (self.adds.remove(&path)
                                || self
                                    .scanner
                                    .query_file_state(&path)
                                    .ok()
                                    .flatten()
                                    .is_some())
                        {
                            self.removes.insert(path);
                            return true;
                        }
                        return false;
                    }
                }
            } else if metadata.is_dir() {
                if !enter_dir || !matches!(operation, Operation::Create | Operation::Any) {
                    return false;
                }
                let mut found = HashSet::new();
                let found_link = if RECURSIVE {
                    visit_directory(&self.scanner, None, physical, &path, Some(&mut found))
                } else {
                    let mut state = lock(&self.scanner.watcher);
                    let Some(handle) = &mut state.handle else {
                        return false;
                    };
                    visit_directory(
                        &self.scanner,
                        Some((&mut handle.watcher, &mut handle.watched_dirs)),
                        physical,
                        &path,
                        Some(&mut found),
                    )
                };
                match found_link {
                    Ok(true) => {
                        self.full_scan = true;
                        return true;
                    }
                    Ok(false) => {}
                    Err(error) => log::warn!("Error watching new directory: {error}"),
                }
                let added = !found.is_empty();
                for file in found {
                    self.removes.remove(&file);
                    self.adds.insert(file);
                }
                return added;
            }
        }
        let removal = operation == Operation::Remove || (operation == Operation::Any && !exists);
        if !index_path {
            if !exists && removal {
                // A removed directory: drop every tracked file below it.
                return match self.scanner.tracked_paths_under(&path) {
                    Ok(tracked) => {
                        let changed = !tracked.is_empty();
                        for file in tracked {
                            self.adds.remove(&file);
                            self.removes.insert(file);
                        }
                        changed
                    }
                    Err(error) => {
                        log::warn!("Error resolving removed directory contents: {error}");
                        false
                    }
                };
            }
            return false;
        }
        if !exists || removal {
            if !removal {
                return false;
            }
            self.adds.remove(&path);
            self.removes.insert(path);
            return true;
        }
        self.removes.remove(&path);
        self.adds.insert(path);
        true
    }

    fn process(&mut self) {
        let adds: Vec<String> = std::mem::take(&mut self.adds).into_iter().collect();
        let mut removes: Vec<String> = std::mem::take(&mut self.removes).into_iter().collect();
        if std::mem::take(&mut self.full_scan) {
            if let Err(error) = self.scanner.index_all(&self.cancel)
                && !self.cancel.is_cancelled()
            {
                log::warn!("Error rescanning workspace changes: {error}");
            }
            return;
        }
        removes.sort();
        self.index(adds);
        if !removes.is_empty() {
            match self.scanner.remove_missing_files(&self.cancel, removes) {
                Ok(back) => self.index(back),
                Err(error) if !self.cancel.is_cancelled() => {
                    log::warn!("Error removing deleted files: {error}");
                }
                Err(_) => {}
            }
        }
    }

    fn index(&self, mut files: Vec<String>) {
        files.sort();
        if !files.is_empty()
            && let Err(error) = self.scanner.index_files(&self.cancel, files, true, None)
            && !self.cancel.is_cancelled()
        {
            log::warn!("Error indexing changed files: {error}");
        }
    }
}
