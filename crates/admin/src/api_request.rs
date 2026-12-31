//! The index of the requests Administration code sends to Admin API action
//! routes, so the callers of a route are found without reading the workspace.
//! What a request is, is in `api_request_syntax` of the model crate.

use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use swlsp_admin_model::{api_request, api_route_is_requested, is_api_request_file};
use swlsp_parser_js::query as jsquery;
use swlsp_store::{
    DataIndexer, Indexer, Mutation, ParsedFile, Prepared, PreparingIndexer, Result, ResultExt,
    Store, TransactionalClearer, TransactionalRemover,
};
use swlsp_syntax::SyntaxNodeExt;

/// One indexed API route as the Administration IDE layer sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AdminApiRoute {
    pub path: String,
    pub methods: Vec<String>,
    pub file_path: String,
    pub line: u32,
}

/// Read-only view of indexed routes for Administration API route navigation
/// and diagnostics, decoupling the Administration IDE crates from
/// `swlsp-symfony`.
pub trait AdminApiRouteLookup: Send + Sync {
    fn revision(&self) -> u64;
    fn routes(&self) -> Result<Vec<AdminApiRoute>>;
}

/// Type-erased [`AdminApiRouteLookup`] handle registered on workspace services.
#[derive(Clone)]
pub struct AdminApiRoutes(pub Arc<dyn AdminApiRouteLookup>);

/// One request of an Administration file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApiRequestUsage {
    /// Upper case: `GET`, `POST`, …
    pub method: String,
    /// `/api/…`, with [`API_PATH_WILDCARD`] for what is only known at runtime.
    pub path: String,
    pub file: String,
    /// The path argument, as zero-based UTF-16 positions.
    pub start_line: u32,
    pub start_character: u32,
    pub end_line: u32,
    pub end_character: u32,
}

/// The requests of every Administration file.
pub struct ApiRequestIndex {
    requests: DataIndexer<ApiRequestUsage>,
}

/// Every request is stored under one key: there are few, and a path with
/// runtime parts cannot be looked up by a route path.
const REQUEST_KEY: &str = "request";

impl ApiRequestIndex {
    /// Uses the shared workspace `store`, or an isolated database in
    /// `config_dir` without one.
    pub fn new(config_dir: impl AsRef<Path>, store: Option<&Store>) -> Result<Self> {
        let requests = DataIndexer::repository(
            config_dir.as_ref().join("admin_api_requests.db"),
            "admin.api_requests",
            store,
        )?;
        Ok(Self { requests })
    }

    pub fn revision(&self) -> u64 {
        self.requests.revision()
    }

    /// The requests a route with `path` and `methods` (none: every method)
    /// answers, by file and position.
    pub fn requests_to(&self, path: &str, methods: &[String]) -> Result<Vec<ApiRequestUsage>> {
        let all: Arc<[ApiRequestUsage]> = self.requests.get_all_values_view()?;
        let mut result: Vec<ApiRequestUsage> = all
            .iter()
            .filter(|request| {
                api_route_is_requested(path, &request.path)
                    && (methods.is_empty()
                        || methods
                            .iter()
                            .any(|method| method.eq_ignore_ascii_case(&request.method)))
            })
            .cloned()
            .collect();
        result.sort_by(|left, right| {
            (&left.file, left.start_line, left.start_character).cmp(&(
                &right.file,
                right.start_line,
                right.start_character,
            ))
        });
        Ok(result)
    }
}

struct PreparedApiRequests(Vec<ApiRequestUsage>);

impl ApiRequestIndex {
    fn extract(file: &ParsedFile) -> Option<PreparedApiRequests> {
        let path = file.path();
        if !is_api_request_file(path) {
            return None;
        }
        let mut requests: Vec<ApiRequestUsage> = Vec::new();
        if file.source().contains("httpClient")
            && let Some(tree) = file.syntax_tree()
        {
            let lines = file.line_index();
            for call in jsquery::iter_calls(&tree.root(), &[]) {
                let Some(request) = api_request(&call) else {
                    continue;
                };
                let range = request.argument.range_trimmed_trivia();
                let (start_line, start_character) = lines.position_utf16(range.start().into());
                let (end_line, end_character) = lines.position_utf16(range.end().into());
                requests.push(ApiRequestUsage {
                    method: request.verb.to_uppercase(),
                    path: request.path,
                    file: path.to_owned(),
                    start_line,
                    start_character,
                    end_line,
                    end_character,
                });
            }
        }
        Some(PreparedApiRequests(requests))
    }

    fn persist(&self, file: &ParsedFile, prepared: &PreparedApiRequests) -> Result<()> {
        let path = file.path();
        // Saving an empty list drops what the file held before.
        self.requests
            .batch_save_items_in(
                file.mutation(),
                [(
                    path,
                    prepared.0.iter().map(|request| (REQUEST_KEY, request)),
                )],
            )
            .context("saving administration API requests")
    }
}

impl Indexer for ApiRequestIndex {
    fn id(&self) -> &str {
        "admin.api_requests"
    }

    fn index(&self, file: &ParsedFile) -> Result<()> {
        let Some(prepared) = Self::extract(file) else {
            return Ok(());
        };
        self.persist(file, &prepared)
    }

    fn removed_files(&self, paths: &[String]) -> Result<()> {
        self.requests
            .batch_delete_by_file_paths(paths)
            .context("removing administration API requests")
    }

    fn close(&self) -> Result<()> {
        self.requests.close()
    }

    fn clear(&self) -> Result<()> {
        self.requests.clear()
    }

    fn as_preparing(&self) -> Option<&dyn PreparingIndexer> {
        Some(self)
    }

    fn as_transactional_remover(&self) -> Option<&dyn TransactionalRemover> {
        Some(self)
    }

    fn as_transactional_clearer(&self) -> Option<&dyn TransactionalClearer> {
        Some(self)
    }
}

impl PreparingIndexer for ApiRequestIndex {
    fn prepare(&self, file: &ParsedFile) -> Result<Option<Prepared>> {
        Ok(Self::extract(file).map(|prepared| Box::new(prepared) as Prepared))
    }

    fn index_prepared(&self, file: &ParsedFile, prepared: Option<&Prepared>) -> Result<()> {
        let Some(prepared) = prepared.and_then(|value| value.downcast_ref::<PreparedApiRequests>())
        else {
            return Ok(());
        };
        self.persist(file, prepared)
    }
}

impl TransactionalRemover for ApiRequestIndex {
    fn removed_files_in(&self, paths: &[String], mutation: &Mutation) -> Result<()> {
        self.requests
            .batch_delete_by_file_paths_in(Some(mutation), paths)
    }
}

impl TransactionalClearer for ApiRequestIndex {
    fn clear_in(&self, mutation: &Mutation) -> Result<()> {
        self.requests.clear_in(Some(mutation))
    }
}
