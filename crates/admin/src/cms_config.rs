//! CMS block/element resolution on AdminComponentIndexer.

use crate::*;
pub(crate) use swlsp_admin_model::{ConfigConstant, config_constants};

impl AdminComponentIndexer {
    pub fn cms_block(&self, name: &str) -> Option<CmsBlock> {
        let documents = self.live_legacy_document_snapshots();
        let registrations = self
            .cms_registration_with_documents(AdminCMSRegistrationKind::Block, name, &documents)
            .ok()?;
        let [block] = registrations.as_slice() else {
            return None;
        };
        let mut slots = BTreeMap::new();
        for slot in &block.slots {
            // Only offer static keys and element names that can be inserted
            // verbatim in a quoted Twig argument or an element filename.
            if ![&slot.slot, &slot.name].into_iter().all(|s| {
                !s.is_empty()
                    && s.chars()
                        .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.'))
            }) {
                continue;
            }
            if slots
                .insert(
                    slot.slot.clone(),
                    CmsBlockSlot {
                        element: slot.name.clone(),
                        range: slot.slot_range,
                    },
                )
                .is_some()
            {
                return None;
            }
        }
        if slots.is_empty() {
            return None;
        }
        Some(CmsBlock {
            name: block.name.clone(),
            path: block.file_path.clone(),
            live_source: documents
                .iter()
                .find(|doc| doc.path == block.file_path)
                .and_then(|doc| doc.document.cms_source.clone()),
            slots,
        })
    }

    pub fn cms_config(&self, element: &str) -> Option<CmsConfig> {
        let documents = self.live_legacy_document_snapshots();
        let live = |path: &str| {
            documents
                .iter()
                .find(|doc| doc.path == path)
                .map(|doc| &doc.document)
        };
        let registrations = self
            .cms_registration_with_documents(AdminCMSRegistrationKind::Element, element, &documents)
            .ok()?;
        let [registration] = registrations.as_slice() else {
            return None;
        };
        let path = &registration.file_path;
        match registration.default_config.as_ref()? {
            AdminCmsConfig::Inline(fields) => Some(CmsConfig {
                fields: fields.clone(),
                live_source: live(path).and_then(|doc| doc.cms_source.clone()),
                path: path.clone(),
            }),
            AdminCmsConfig::Imported(import) => {
                for path in admin_type_import_candidates(path, &import.source) {
                    if let Some(doc) = live(&path) {
                        if let Some(config) = doc.cms_constants.get(&import.imported_name) {
                            return Some(CmsConfig {
                                path,
                                fields: config.fields.clone(),
                                live_source: doc.cms_source.clone(),
                            });
                        }
                        continue;
                    }
                    let values = self.cms_constants.get_values_by_path_view(&path).ok()?;
                    if let Some(config) = values.iter().find(|c| c.name == import.imported_name) {
                        return Some(CmsConfig {
                            path,
                            fields: config.fields.clone(),
                            live_source: None,
                        });
                    }
                }
                None
            }
        }
    }
}
