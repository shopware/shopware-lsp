---
name: shopware-lifecycle-review
description: Review Shopware 6 plugin installation, upgrades, activation, deactivation and uninstall. Trace ownership of plugin-created resources and distinguish cleanup omissions from intentional retention or removal of shared data.
---

# Follow a plugin's resources through its lifetime

Start with the plugin class and migrations. Use `shopware_workspace_symbols` and `shopware_references` when available to follow setup services, installers and cleanup helpers. Read the installed Shopware implementation for automatic cleanup and ordering. Check earlier versions when the current installer no longer creates a resource named by the remover.

## Verify the call, then the effect

For each resource compare fresh install with an upgrade from a release that predates it. Trace the invoked helper and context argument through the entire hook, including work after a delegated call. For example, a new field set may be created only on fresh install, or an uninstall hook may call the installer by mistake. Shared setup can be deliberate on update. Check its writes and repeatability before reporting it.

Keep destructive database upgrades separate from plugin removal. If `updateDestructive()` drops current tables, trace what a later destructive migration run would do to an installed plugin. Conversely, verify whether a cleanup path placed there ever runs on uninstall. Check the target Shopware version's actual dispatch.

Read migrations in execution order. Compare filenames, class names and returned timestamps, especially repeated or artificial sequences. For a new step that creates several independent tables, trace a failure after the first creation and what a retry sees. For removals, derive child-before-parent order from foreign keys and check whether the code disables enforcement instead. Preserve already released history when recommending a correction.

## Build an ownership inventory

For each table, column, custom field set, template, media object, scheduled task or configuration key, record the following in one row.

| Identity and scope | Install | Upgrade | Ownership evidence | Deactivate | Keep data | Remove data |
| --- | --- | --- | --- | --- | --- | --- |
| Stable ID, technical name or key and channel | Creation site | Migration or helper | Created, reused, shared or unknown | Effect | Effect | Effect |

Trace both branches of `keepUserData()` through early returns and delegated methods. Match the exact creation and deletion predicates, including cascade effects. If an upsert can reuse an existing record, establish how the plugin distinguishes it from a new one. Account for references from existing orders and merchant content before recommending deletion.

Follow indirect resources such as a default media folder created alongside a custom field, translated template rows and child associations. Verify that the cleanup operation can complete with the supplied context and deletion order. Separate framework-managed plugin settings from additional keys outside that scope. Check activation flags separately from stored merchant data. A product being deactivated in a feed and an empty plugin hook are both poor evidence of destructive plugin deactivation.

For configuration, derive the exact managed keys from the target version's configuration reader and `SystemConfigService::deletePluginConfiguration()`. Compare the file it reads, domain, field names and channel scopes with the plugin's writes and deletion predicate. A custom domain, a legacy key and per-user preferences can have different owners. A shared prefix alone cannot establish redundant cleanup or justify deleting every match.

## Test the disputed transition

Use only an authorized disposable fixture. Otherwise describe the experiment and mark its result pending.

1. Start from a fresh install or the last released version that created the disputed record. Seed a merchant edit and an unrelated record with a similar name. Record IDs and values.
2. For upgrade findings, compare updating while active and inactive, then activating again. Check for duplicate setup, missing defaults and overwritten edits.
3. Deactivate and reactivate. Compare persisted business data separately from temporary registrations and enabled flags.
4. From identical snapshots, exercise both uninstall choices. Compare the inventory and reinstall once. Check for orphaned records, loss of retained data or collisions on reinstall.

Report the first inconsistent transition with the creation and cleanup locations, before/after values and the ownership evidence. When ownership is uncertain, ask for the missing version or fixture. Never recommend a broader delete predicate based on naming alone.
