//! Symfony authoring features: completion, code actions, and code generators.

pub mod codeaction;
pub mod completion;
mod completions;

use std::sync::Arc;

use swlsp_ide::{Domain, Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;

pub const DOMAIN: Domain = Domain {
    id: "symfony.authoring",
    register,
};

fn register(server: &Registrar<'_>, s: &Services) {
    completions::register(server, s);

    let php = || s.php();
    let services = s.require::<swlsp_symfony::ServiceIndex>();
    server.action(Arc::new(codeaction::ServiceTagCodeActionProvider::new(
        php(),
    )));
    server.action(Arc::new(
        codeaction::XmlServiceSuggestionCodeActionProvider::new(Some(services.clone()), php()),
    ));
    server.action(Arc::new(
        codeaction::PropertyServiceCodeActionProvider::new(php(), Some(services.clone()))
            .with_language_levels(s.php_language_levels()),
    ));
    // Offers its generators as code actions and runs them as commands.
    let generators = Arc::new(codeaction::SymfonyGeneratorProvider::new(
        php(),
        Some(services),
    ));
    server.action(generators.clone());
    server.command(generators);
    server.action(Arc::new(
        codeaction::InvokableCommandMigrationCodeActionProvider::new(php()),
    ));
    server.action(Arc::new(
        codeaction::CommandInvokeParameterCodeActionProvider::new(php()),
    ));
    server.action(Arc::new(codeaction::RouteAttributeCodeActionProvider::new(
        php(),
    )));
    server.action(Arc::new(
        codeaction::RouteActionParameterCodeActionProvider::new(),
    ));
}
