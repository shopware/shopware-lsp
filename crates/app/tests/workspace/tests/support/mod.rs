//! Helpers shared across workspace integration tests.

mod client;
pub mod occurrences;

pub use client::{TIMEOUT, TestClient, framework_client_options};

use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use serde_json::{Value, json};
use swlsp_lsp::Server;

impl TestClient {
    pub fn initialize(&self, root: &Path, options: Value) -> Value {
        let result = self.call(
            "initialize",
            json!({
                "rootUri": swlsp_uriutil::file_uri(&root.to_string_lossy()),
                "initializationOptions": options,
                "capabilities": {},
            }),
        );
        self.notify("initialized", json!({}));
        result
    }

    pub fn open(&self, uri: &str, version: i32, text: &str) {
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri, "version": version, "text": text}}),
        );
    }

    pub fn change(&self, uri: &str, version: i32, text: &str) {
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": uri, "version": version},
                "contentChanges": [{"text": text}],
            }),
        );
    }

    pub fn close_document(&self, uri: &str) {
        self.notify(
            "textDocument/didClose",
            json!({"textDocument": {"uri": uri}}),
        );
    }

    /// Waits until diagnostics were published for every URI and returns the
    /// last publication seen for each.
    pub fn wait_diagnostics(&self, uris: &[&str]) -> HashMap<String, Value> {
        let deadline = Instant::now() + TIMEOUT;
        let mut results = HashMap::new();
        while uris.iter().any(|uri| !results.contains_key(*uri)) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let params = self.published.recv_timeout(remaining).unwrap_or_else(|_| {
                panic!(
                    "timed out waiting for diagnostics: {:?}",
                    uris.iter()
                        .filter(|uri| !results.contains_key(**uri))
                        .collect::<Vec<_>>()
                )
            });
            let uri = params["uri"].as_str().unwrap_or_default().to_owned();
            if uris.contains(&uri.as_str()) {
                results.insert(uri, params);
            }
        }
        results
    }

    /// Waits for a notification with `method`.
    pub fn wait_notification(&self, method: &str) -> Value {
        self.wait_any_notification(&[method], TIMEOUT).1
    }
}

pub fn write_file(root: &Path, relative: &str, content: &str) -> std::path::PathBuf {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    // A plain write truncates first, and the watcher can index the empty file.
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap()).unwrap();
    std::io::Write::write_all(&mut file, content.as_bytes()).unwrap();
    file.persist(&path).unwrap();
    path
}

pub fn file_uri(path: &Path) -> String {
    swlsp_uriutil::file_uri(&path.to_string_lossy())
}

/// A test server for `root` with the
/// production workspace factory caching below `cache`.
pub fn workspace_server(root: &Path, cache: &Path) -> Server {
    let server = Server::new(None, &root.to_string_lossy(), "test");
    server.set_workspace_factory(crate::workspace_factory_in(cache.to_path_buf()));
    server
}
