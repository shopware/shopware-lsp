//! The Symfony domain: the service container, routing, console, events,
//! messenger, Doctrine, serializer, validation, assets and configuration.

mod actions;
pub mod analytics;
pub mod codelens;
pub mod commands;
pub mod definition;
pub mod hover;
pub mod inlay;
mod navigation;
pub mod reference;
pub mod symbol;

use std::sync::Arc;

use swlsp_ide::{Domain, Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;
use swlsp_language::LanguageId;
use swlsp_lsp::comment_suppression_reader;

pub const DOMAIN: Domain = Domain {
    id: "symfony",
    register,
};

fn register(server: &Registrar<'_>, s: &Services) {
    server.suppressions(
        LanguageId::Yaml,
        comment_suppression_reader(&[swlsp_parser_yaml::syntax::TK_COMMENT]),
    );
    server.suppressions(
        LanguageId::Xml,
        comment_suppression_reader(&[
            swlsp_parser_xml::syntax::XML_COMMENT,
            swlsp_parser_xml::syntax::TK_COMMENT,
        ]),
    );
    navigation::register(server, s);
    actions::register(server, s);

    let services = s.require::<swlsp_symfony::ServiceIndex>();
    let routes = s.require::<swlsp_symfony::RouteIndexer>();
    let console = s.require::<swlsp_console::Index>();
    let translations = s.require::<swlsp_translation::Index>();

    server.inlay_hint(Arc::new(crate::inlay::ServiceArgumentProvider::new(
        Some(services.clone()),
        s.php(),
    )));
    server.inlay_hint(Arc::new(crate::inlay::RouteControllerProvider::new(
        Some(services.clone()),
        s.php(),
    )));
    server.inlay_hint(Arc::new(crate::inlay::RoutePathProvider::new(
        routes.clone(),
        s.php(),
    )));
    server.workspace_symbol_source(Arc::new(
        crate::symbol::SymfonyWorkspaceSymbolProvider::new(
            Some(services),
            Some(routes),
            Some(console),
            Some(translations),
            s.php(),
        ),
    ));
}
