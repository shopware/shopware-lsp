//! Rule help for Shopware entity snapshot and administration module rules.

use swlsp_lsp::RuleHelp;

const fn help(
    code: &'static str,
    fix: &'static str,
    exceptions: &'static str,
    opt_out: &'static str,
) -> RuleHelp {
    RuleHelp {
        code,
        fix,
        exceptions,
        opt_out,
    }
}

pub(crate) const SCAFFOLD: &[RuleHelp] = &[
    help(
        "shopware.entity_snapshot.invalid",
        "Do not edit snapshot files by hand: restore the file from version control, or \
         recreate it with the entity schema tools (shopware_entity_schema_preview and \
         shopware_entity_schema_apply).",
        "",
        "",
    ),
    help(
        "shopware.entity_snapshot.graph",
        "Restore the snapshot files from version control; their parent links no longer form \
         one history.",
        "",
        "",
    ),
    help(
        "shopware.entity_snapshot.parent_missing",
        "Restore the missing parent snapshots from version control; a snapshot may only be \
         removed together with everything that follows it.",
        "",
        "",
    ),
    help(
        "shopware.entity_snapshot.reconcile",
        "Two branches each added a snapshot. Reconcile them with the entity schema tool \
         shopware_entity_schema_reconcile, which writes one snapshot following both.",
        "",
        "",
    ),
    help(
        "shopware.entity_snapshot.migration_missing",
        "Restore the migration the snapshot references; a released migration must not be \
         deleted.",
        "",
        "",
    ),
    help(
        "shopware.entity_snapshot.migration_changed",
        "Revert the change to the migration and put it into a new migration; a migration \
         that has run on an installation is not run again.",
        "",
        "",
    ),
    help(
        "shopware.entity_snapshot.schema_drift",
        "The entity definitions were changed without a snapshot and migration. Apply the \
         change through the entity schema tools (shopware_entity_schema_load, _preview, \
         _apply), which write both.",
        "",
        "",
    ),
    help(
        "shopware.admin_module.invalid",
        "Correct the description so that it fits the entity: name fields the entity has, give a field without a derived input a component, and keep every field in one card. The message names what is wrong.",
        "Only src/Resources/shopware-lsp/admin-modules.yaml of a plugin is read, and only entities the plugin defines itself can be described.",
        "",
    ),
    help(
        "shopware.admin_module.outdated",
        "Apply the quick fix \"Generate Administration modules\": it writes the files of every described module as one edit. When a generated file was edited by hand, move the change into a file of your own first (Shopware.Component.override and Twig blocks), or set managed: false on the page to take it over.",
        "Files outside the generated directory of a module are never compared or written, except the import of the module in main.js.",
        "Set managed: false on listing or detail: the page is written once more outside generated/ and never again.",
    ),
];
