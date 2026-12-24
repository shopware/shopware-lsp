//! Unsaved app XML overrides the index. Refresh only scripts under the
//! changed manifest or config file, including on close.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use swlsp_ide::Registrar;
use swlsp_lsp::{DocumentObserver, TextDocument};
use swlsp_uriutil::filepath;

pub(crate) struct AppEntities {
    pub file: String,
    pub live: Option<Arc<TextDocument>>,
    pub entities: Arc<[swlsp_extension::CustomEntity]>,
}

#[derive(Default)]
struct OpenXml {
    files: HashMap<String, Arc<TextDocument>>,
    revision: u64,
}

#[derive(Default)]
pub(crate) struct ScriptXml(Mutex<OpenXml>);

impl ScriptXml {
    pub fn revision(&self) -> u64 {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).revision
    }

    pub fn get(&self, path: &str) -> Option<Arc<TextDocument>> {
        let open = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if open.files.is_empty() {
            return None;
        }
        open.files.get(&filepath::normalized_key(path)).cloned()
    }

    pub fn custom_entities(
        &self,
        extensions: &swlsp_extension::ExtensionIndexer,
        app: &swlsp_extension::ShopwareExtension,
    ) -> Result<AppEntities, swlsp_lsp::BoxError> {
        let file = filepath::join(&[&app.path, "Resources", "entities.xml"]);
        let live = self.get(&file);
        let entities = if let Some(doc) = &live {
            doc.tree()
                .map(swlsp_extension::custom_entities)
                .unwrap_or_default()
                .into()
        } else {
            extensions.custom_entities(&file)?
        };
        Ok(AppEntities {
            file,
            live,
            entities,
        })
    }

    pub fn register(self: &Arc<Self>, server: &Registrar<'_>) {
        let lsp = server.server.downgrade();
        let xml = self.clone();
        let update = move |uri: &str, document: Option<&Arc<TextDocument>>| {
            let Some(suffix) = [
                "/manifest.xml",
                "/Resources/config/config.xml",
                "/Resources/entities.xml",
            ]
            .into_iter()
            .find(|suffix| uri.ends_with(suffix)) else {
                return;
            };
            let Ok(path) = swlsp_uriutil::path(uri) else {
                return;
            };
            let slash = filepath::to_slash_cow(&path);
            let Some(owner) = slash.strip_suffix(suffix) else {
                return;
            };
            let key = filepath::normalized_key(&path);
            let Some(lsp) = lsp.upgrade() else { return };
            let mut open = xml.0.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(doc) = document {
                open.files.insert(key, doc.clone());
            } else {
                open.files.remove(&key);
            }
            open.revision = open.revision.wrapping_add(1);
            drop(open);
            if !lsp.initialization_options().cli_mode {
                let scripts = filepath::join(&[owner, "Resources", "scripts"]);
                lsp.refresh_open_document_diagnostics(|doc| {
                    doc.uri.contains("scripts")
                        && swlsp_uriutil::path(&doc.uri)
                            .is_ok_and(|file| filepath::rel_within(&scripts, &file).is_some())
                });
            }
        };
        let opened = update.clone();
        server.document_observer(
            "appScriptXml",
            DocumentObserver {
                did_open_or_change: Some(Arc::new(move |doc| opened(&doc.uri, Some(doc)))),
                did_close: Some(Arc::new(move |uri| update(uri, None))),
            },
        );
    }
}
