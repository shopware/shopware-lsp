//! Custom LSP commands editors manage workspace caches with.

use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};
use swlsp_store::{ClearScope, caches_dir, clear_caches, list_caches};

/// The custom LSP commands editors manage caches with.
pub(crate) fn commands(cache_base: &Path) -> Vec<(&'static str, swlsp_lsp::CommandFunc)> {
    let list_base = cache_base.to_owned();
    let clear_base = cache_base.to_owned();
    vec![
        (
            "shopware/cache/list",
            Arc::new(move |_ctx, _params| {
                let caches = list_caches(&list_base)?;
                Ok(json!({
                    "directory": caches_dir(&list_base),
                    "caches": caches,
                }))
            }),
        ),
        (
            "shopware/cache/clear",
            Arc::new(move |_ctx, params: Option<&Value>| {
                let scope = params
                    .and_then(|params| params.get("scope"))
                    .and_then(Value::as_str)
                    .unwrap_or("stale");
                let scope = match scope {
                    "stale" => ClearScope::Stale,
                    "all" => ClearScope::All,
                    // The server's own cache is open: it is rebuilt in
                    // place instead.
                    other => {
                        return Err(format!(
                            "unknown cache scope {other:?}: expected \"stale\" or \"all\"; \
                             shopware/forceReindex rebuilds the cache of this workspace"
                        )
                        .into());
                    }
                };
                let dry_run = params
                    .and_then(|params| params.get("dryRun"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let report = clear_caches(&clear_base, scope, dry_run)?;
                Ok(serde_json::to_value(report)?)
            }),
        ),
    ]
}
