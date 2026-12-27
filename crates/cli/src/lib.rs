//! The `shopware-lsp` CLI binary entry library, wiring [`swlsp_cli_core`] to
//! the production [`swlsp_app`] workspace composition root.

use std::sync::Arc;

pub use swlsp_cli_core::*;
#[doc(hidden)]
pub use swlsp_mcp as mcp;

/// Builds the default production [`swlsp_lsp::Server`] factory backed by
/// [`swlsp_app`].
pub fn default_server_factory() -> ServerFactory {
    swlsp_app::ensure_parsers_linked();
    Arc::new(|version, allow_unsupported_project| {
        swlsp_app::build_server(
            version,
            swlsp_app::Options {
                allow_unsupported_project,
            },
        )
    })
}

/// Creates a CLI [`Runner`] backed by the production [`swlsp_app`] workspace.
pub fn new_runner(options: Options) -> Runner {
    Runner::with_server_factory(options, default_server_factory())
        .with_mcp_handler(Arc::new(swlsp_mcp::run_mcp))
}

/// Opens a [`CliSession`] backed by the production [`swlsp_app`] workspace.
pub fn new_session(cancel: &Cancel, options: SessionOptions) -> Result<CliSession, CliError> {
    CliSession::with_server_factory(cancel, options, default_server_factory())
}

#[cfg(test)]
mod tests;
