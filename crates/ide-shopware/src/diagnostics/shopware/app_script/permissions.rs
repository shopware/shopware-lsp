//! Match effective app privileges against direct service calls and sync operations.
use std::borrow::Cow;

use serde_json::json;
use swlsp_extension::{AppPermission, AppPrivilege, ShopwareExtension};
use swlsp_lsp::{DiagnosticId, Problem};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_shopware_dal::{Definition, entity_definition, unique_class_definition};
use swlsp_syntax::TextRange;
use swlsp_uriutil::filepath;

use super::{EntityUse, ScriptXml};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EntityAccess {
    Read,
    Delete,
    Upsert,
    Other,
}

impl EntityAccess {
    pub(super) fn writer(action: Option<&str>) -> Self {
        match action {
            Some("delete") => Self::Delete,
            Some("upsert") => Self::Upsert,
            _ => Self::Other,
        }
    }
}

pub(super) struct Permissions<'a> {
    manifest: String,
    grants: Cow<'a, [AppPermission]>,
}

impl<'a> Permissions<'a> {
    pub(super) fn for_app(app: &'a ShopwareExtension, xml: &ScriptXml) -> Option<Self> {
        let manifest = filepath::join(&[&app.path, "manifest.xml"]);
        let grants = if let Some(live) = xml.get(&manifest) {
            Cow::Owned(swlsp_extension::parse_manifest_tree(&manifest, live.tree()?)?.permissions)
        } else {
            Cow::Borrowed(app.permissions.as_slice())
        };
        Some(Self { manifest, grants })
    }

    fn allows(&self, entity: &str, privilege: AppPrivilege) -> bool {
        self.grants.iter().any(|grant| {
            privilege
                .granted_entity(&grant.operation, &grant.entity)
                .is_some_and(|name| name == entity || name == "*")
        })
    }

    pub(super) fn read(&self, entity: &str, range: TextRange, problems: &mut Vec<Problem>) {
        if self.allows(entity, AppPrivilege::Read) {
            return;
        }
        problems.push(Problem {
            id: DiagnosticId::from("app_script.permission-missing"),
            range,
            message: format!("App manifest needs read permission for entity '{entity}'"),
            severity: Some(DiagnosticSeverity::ERROR),
            source: "shopware-lsp".to_owned(),
            payload: Some(json!({"entity":entity,"manifest":self.manifest})),
            ..Problem::default()
        });
    }

    pub(super) fn write(
        &self,
        usage: &EntityUse,
        definitions: &[Definition],
        problems: &mut Vec<Problem>,
    ) {
        use AppPrivilege::{Create, Delete, Update};
        // Shopware validates translation commands on the parent resource.
        // A direct translation upsert has no parent command, so it needs update.
        let mut entity = usage.entity.as_str();
        let mut translation = false;
        if let Some(definition) = entity_definition(definitions, entity)
            && definition.kind == "translation"
        {
            let Some(parent) = unique_class_definition(definitions, &definition.translation_parent)
            else {
                return;
            };
            entity = &parent.name;
            translation = true;
        }
        let (operation, required, missing) = match usage.access {
            EntityAccess::Delete => ("delete", "delete", !self.allows(entity, Delete)),
            EntityAccess::Upsert if translation => {
                ("update", "update", !self.allows(entity, Update))
            }
            // An explicit id can still insert a new entity. Without database
            // state only the absence of both privileges is conclusive.
            EntityAccess::Upsert => (
                "upsert",
                "create or update",
                !self.allows(entity, Create) && !self.allows(entity, Update),
            ),
            _ => return,
        };
        if missing {
            problems.push(Problem {
                id: DiagnosticId::from("app_script.write-permission-missing"),
                range: usage.range,
                message: format!("App manifest needs {required} permission for entity '{entity}'"),
                severity: Some(DiagnosticSeverity::ERROR),
                source: "shopware-lsp".to_owned(),
                payload: Some(
                    json!({"entity":entity,"operation":operation,"manifest":self.manifest}),
                ),
                ..Problem::default()
            });
        }
    }
}
