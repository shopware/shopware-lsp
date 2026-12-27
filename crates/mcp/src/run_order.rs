//! "What runs here, and in what order?" for agents: the chains of an event,
//! a service tag, a service or a route, through the language server's
//! `shopware/run-order/get`.

use serde::Deserialize;
use serde_json::{Value, json};
use swlsp_scaffold_protocol::GET_RUN_ORDER_COMMAND;

use super::ToolCall;
use super::catalog::{with_paths, with_similar};
use swlsp_cli_core::CliError;

pub(super) const TOOL: &str = "shopware_run_order";

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Input {
    target: String,
}

pub(super) fn run(runtime: &ToolCall<'_>, input: Input) -> Result<Value, CliError> {
    let params = json!({"target": input.target});
    let found: Value =
        runtime.with_session(|session| session.call(GET_RUN_ORDER_COMMAND, params))?;
    if let Some(error) = found["error"].as_str() {
        return Err(CliError::fail(with_similar(
            error.to_owned(),
            "names",
            &found["similar"],
        )));
    }
    Ok(with_paths(runtime, found))
}
