use std::os::unix::fs::symlink;

use super::*;

#[test]
fn scan_follows_linked_trees_once_under_stable_workspace_paths() {
    let root = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let project = root.path();
    let plugin = external.path().join("plugin");
    let vendor = external.path().join("vendor");
    let real = write(&project.join("lib/Real.php"), "<?php");
    write(&plugin.join("src/Plugin.php"), "<?php");
    write(&plugin.join("src/generated/Ignored.php"), "<?php");
    write(&plugin.join("node_modules/Ignored.php"), "<?php");
    write(&vendor.join("pkg/Dependency.php"), "<?php");
    let single = write(&external.path().join("Single.php"), "<?php");
    symlink(&single, project.join("Single.php")).unwrap();
    symlink(&plugin, project.join("Z")).unwrap();
    symlink(&plugin, project.join("A")).unwrap();
    symlink(&vendor, plugin.join("vendor")).unwrap();
    symlink(&plugin, vendor.join("plugin")).unwrap();
    symlink(project, plugin.join("back")).unwrap();
    symlink(".", plugin.join("self")).unwrap();
    symlink("lib", project.join("alias")).unwrap();
    symlink("missing", project.join("missing.php")).unwrap();
    symlink("loop", project.join("loop")).unwrap();
    symlink(project.parent().unwrap(), project.join("parent")).unwrap();
    let mut scanner = scanner(project, &cache.path().join("scanner.db"), None);
    scanner.set_excluded_paths(&["**/generated/**"]).unwrap();
    let indexer = Arc::new(MockIndexer::default());
    scanner.add_indexer(indexer.clone());
    let expected = [
        text(&real),
        text(&project.join("Single.php")),
        text(&project.join("A/src/Plugin.php")),
        text(&project.join("A/vendor/pkg/Dependency.php")),
    ]
    .into();
    for _ in 0..2 {
        scanner.index_all(&none()).unwrap();
        assert_eq!(*indexer.indexed.lock().unwrap(), expected);
    }
    assert_eq!(indexer.index_calls(&project.join("A/src/Plugin.php")), 1);
    std::fs::remove_file(project.join("A")).unwrap();
    scanner.index_all(&none()).unwrap();
    assert!(!indexer.has(&project.join("A/src/Plugin.php")));
    assert!(indexer.has(&project.join("Z/src/Plugin.php")));
    scanner.close().unwrap();
}

#[test]
fn watcher_routes_external_changes_through_the_workspace_link() {
    let root = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let link = root.path().join("src");
    symlink(external.path(), &link).unwrap();
    let mut scanner = scanner(root.path(), &cache.path().join("scanner.db"), None);
    let indexer = Arc::new(MockIndexer::default());
    scanner.add_indexer(indexer.clone());
    scanner.index_all(&none()).unwrap();
    scanner.start_watcher().unwrap();

    let timeout = Duration::from_secs(5);
    let real = write(&external.path().join("New/Example.php"), "<?php");
    let logical = link.join("New/Example.php");
    assert!(eventually(timeout, || indexer.has(&logical)));
    assert!(!indexer.has(&real));
    write(&real, "<?php class Changed {}");
    assert!(eventually(timeout, || indexer.content(&logical)
        == "<?php class Changed {}"));
    std::fs::remove_file(real).unwrap();
    assert!(eventually(timeout, || !indexer.has(&logical)));
    scanner.close().unwrap();
}

#[test]
fn watcher_reconciles_links_created_retargeted_and_removed_while_running() {
    let root = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let first = external.path().join("first");
    let second = external.path().join("second");
    write(&first.join("First.php"), "<?php");
    write(&second.join("Second.php"), "<?php");
    let link = root.path().join("plugin");
    let mut scanner = scanner(root.path(), &cache.path().join("scanner.db"), None);
    let indexer = Arc::new(MockIndexer::default());
    scanner.add_indexer(indexer.clone());
    scanner.index_all(&none()).unwrap();
    scanner.start_watcher().unwrap();

    let timeout = Duration::from_secs(5);
    symlink(&first, &link).unwrap();
    assert!(eventually(timeout, || indexer.has(&link.join("First.php"))));
    let retarget = |target: &Path| {
        let replacement = root.path().join("replacement");
        symlink(target, &replacement).unwrap();
        std::fs::rename(replacement, &link).unwrap();
    };
    retarget(&second);
    assert!(eventually(timeout, || indexer
        .has(&link.join("Second.php"))
        && !indexer.has(&link.join("First.php"))));
    write(&second.join("Added.php"), "<?php");
    assert!(eventually(timeout, || indexer.has(&link.join("Added.php"))));
    let empty = || indexer.indexed.lock().unwrap().is_empty();
    retarget(&external.path().join("missing"));
    assert!(eventually(timeout, empty));
    retarget(&first);
    assert!(eventually(timeout, || indexer.has(&link.join("First.php"))));
    std::fs::remove_file(&link).unwrap();
    assert!(eventually(timeout, empty));
    scanner.close().unwrap();
}

#[test]
fn watcher_preserves_watch_across_alias_handover_and_reconciles_dangling_file_links() {
    let root = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let plugin = external.path().join("plugin");
    let nested_ext = external.path().join("nested");
    write(&plugin.join("Initial.php"), "<?php");
    write(&nested_ext.join("Nested.php"), "<?php");
    let single_target = write(&external.path().join("Single.php"), "<?php");
    let single_link = root.path().join("Single.php");
    symlink(&single_target, &single_link).unwrap();
    symlink(&plugin, root.path().join("A")).unwrap();
    symlink(&plugin, root.path().join("Z")).unwrap();

    let mut scanner = scanner(root.path(), &cache.path().join("scanner.db"), None);
    let indexer = Arc::new(MockIndexer::default());
    scanner.add_indexer(indexer.clone());
    scanner.index_all(&none()).unwrap();
    assert!(indexer.has(&root.path().join("A/Initial.php")));
    assert!(indexer.has(&single_link));
    scanner.start_watcher().unwrap();

    let timeout = Duration::from_secs(5);
    // Removing A hands ownership of the same physical target to Z without
    // losing watch coverage for subsequent edits inside `plugin`.
    std::fs::remove_file(root.path().join("A")).unwrap();
    assert!(eventually(timeout, || indexer
        .has(&root.path().join("Z/Initial.php"))
        && !indexer.has(&root.path().join("A/Initial.php"))));
    write(&plugin.join("AfterHandover.php"), "<?php");
    assert!(eventually(timeout, || indexer
        .has(&root.path().join("Z/AfterHandover.php"))));

    // Moving a new directory that already contains a directory link triggers
    // full reconciliation and indexes through the workspace path.
    let staged = external.path().join("staged");
    std::fs::create_dir_all(&staged).unwrap();
    symlink(&nested_ext, staged.join("linked")).unwrap();
    std::fs::rename(&staged, root.path().join("moved")).unwrap();
    assert!(eventually(timeout, || indexer
        .has(&root.path().join("moved/linked/Nested.php"))));

    // Retargeting a live file symlink to a missing path drops it from the index.
    let replacement = root.path().join("single-replacement");
    symlink(external.path().join("does-not-exist.php"), &replacement).unwrap();
    std::fs::rename(replacement, &single_link).unwrap();
    assert!(eventually(timeout, || !indexer.has(&single_link)));

    scanner.close().unwrap();
}
