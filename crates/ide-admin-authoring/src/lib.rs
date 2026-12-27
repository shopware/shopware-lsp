//! Administration authoring features: completion, code actions, rename,
//! signature help, inlay hints, and component catalog commands.

pub mod codeaction;
pub mod commands;
pub mod completion;
pub mod inlay;
pub mod refactor;
pub mod signature;

use std::sync::Arc;

use swlsp_ide::{Domain, Registrar, Services};
use swlsp_lsp::WorkspaceEditHost;

pub const DOMAIN: Domain = Domain {
    id: "administration.authoring",
    register,
};

fn register(server: &Registrar<'_>, s: &Services) {
    if !server.domain_enabled("administration") {
        return;
    }
    let admin = s.get::<swlsp_admin::AdminComponentIndexer>();
    let extensions = s.require::<swlsp_extension::ExtensionIndexer>();
    server.action(Arc::new(codeaction::AdminContextProvider::new()));
    let host: Arc<dyn WorkspaceEditHost> = Arc::new(server.server.downgrade());
    // Offers the override as a code action and runs it as a command.
    let twig_override = Arc::new(codeaction::AdminTwigOverrideProvider::new(
        admin.clone(),
        Some(extensions),
        Some(host),
    ));
    server.action(twig_override.clone());
    server.command(twig_override);

    let Some(admin) = &admin else {
        return;
    };
    let index = || admin.clone();
    server.command(Arc::new(commands::AdminComponentCatalogProvider::new(
        index(),
    )));
    server.completion(Arc::new(crate::completion::AdminCompletionProvider::new(
        index(),
    )));
    server.signature_help(Arc::new(crate::signature::AdminSignatureProvider::new(
        index(),
    )));
    server.rename(Arc::new(crate::refactor::AdminRenameProvider::new(Some(
        index(),
    ))));
    server.inlay_hint(Arc::new(crate::inlay::AdminParameterProvider::new(index())));
}
