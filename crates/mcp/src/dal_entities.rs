//! The DAL entity catalog for agents: one tool that searches the entities or
//! describes one, through the language server's `shopware/dal/entities/*`
//! commands.

use serde::Deserialize;
use serde_json::{Value, json};

use super::ToolCall;
use super::catalog::{entries, with_paths, with_similar};
use super::tools::bounded_limit;
use swlsp_cli_core::CliError;

pub(super) const TOOL: &str = "shopware_dal_entities";

const DEFAULT_LIMIT: i64 = 50;
const MAXIMUM_LIMIT: i64 = 200;

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Input {
    entity: String,
    association_path: String,
    search: String,
    max_results: i64,
}

pub(super) fn run(runtime: &ToolCall<'_>, input: Input) -> Result<Value, CliError> {
    let entity = input.entity.trim();
    if entity.is_empty() {
        if !input.association_path.trim().is_empty() {
            return Err(CliError::fail("associationPath requires entity"));
        }
        return search(runtime, &input);
    }
    if !input.search.trim().is_empty() {
        return Err(CliError::fail("pass either entity or search, not both"));
    }
    let params = json!({"entity": entity, "path": input.association_path});
    let mut found: Value =
        runtime.with_session(|session| session.call("shopware/dal/entities/get", params))?;
    if found["entity"].is_null() {
        let message = found["error"].as_str().unwrap_or("unknown DAL entity");
        return Err(CliError::fail(with_similar(
            message.to_owned(),
            "names",
            &found["similar"],
        )));
    }
    Ok(json!({"entity": with_paths(runtime, found["entity"].take())}))
}

fn search(runtime: &ToolCall<'_>, input: &Input) -> Result<Value, CliError> {
    let limit = bounded_limit(
        input.max_results,
        DEFAULT_LIMIT,
        MAXIMUM_LIMIT,
        "maxResults",
    )?;
    let params = json!({"search": input.search, "limit": limit});
    let mut listed: Value =
        runtime.with_session(|session| session.call("shopware/dal/entities/list", params))?;
    let total = listed["total"].as_u64().unwrap_or(0);
    Ok(json!({
        "total": total,
        "truncated": total > entries(&listed["entities"]).len() as u64,
        "entities": with_paths(runtime, listed["entities"].take()),
    }))
}
