//! "How do I change this?" for agents: the ways to change what a service or a
//! route does, through the language server's `shopware/extension-points/get`.

use serde::Deserialize;
use serde_json::{Value, json};
use swlsp_ide_shopware_scaffold::extension_points::GET_EXTENSION_POINTS_COMMAND;

use super::ToolCall;
use super::catalog::{with_paths, with_similar};
use crate::CliError;

pub(super) const TOOL: &str = "shopware_extension_points";

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Input {
    target: String,
}

pub(super) fn run(runtime: &ToolCall<'_>, input: Input) -> Result<Value, CliError> {
    let params = json!({"target": input.target});
    let found: Value =
        runtime.with_session(|session| session.call(GET_EXTENSION_POINTS_COMMAND, params))?;
    if let Some(error) = found["error"].as_str() {
        return Err(CliError::fail(with_similar(
            error.to_owned(),
            "names",
            &found["similar"],
        )));
    }
    Ok(with_paths(runtime, found))
}
