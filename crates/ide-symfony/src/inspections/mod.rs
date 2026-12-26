//! Inspections of the Symfony domain: each declares its languages and
//! codes, runs analyzers of [`crate::diagnostics`] and binds quick fixes.

mod help;
mod services;

pub use services::*;
use swlsp_ide::inspections::analyzer_inspection as analyzer;
use swlsp_ide::{Registrar, Services};
// The shared inspection contract, so the inspections find it beside themselves.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::inspections::*;

use crate::diagnostics;

pub(crate) fn register(server: &Registrar<'_>, s: &Services) {
    let php = || s.php();
    let services = s.require::<swlsp_symfony::ServiceIndex>();
    let routes = s.require::<swlsp_symfony::RouteIndexer>();
    server.rule_help("symfony", help::SYMFONY);
    let add = |inspection| server.inspection(inspection);

    add(analyzer(diagnostics::EmbeddedLanguageAnalyzer::new(php())));
    add(analyzer(diagnostics::ConsoleAnalyzer::new(
        Some(s.require::<swlsp_console::Index>()),
        php(),
    )));
    add(new_invokable_command(php()));
    add(new_request_get(php()));
    add(new_event_constant(php()));
    add(analyzer(diagnostics::DoctrineAnalyzer::new(
        Some(s.require::<swlsp_doctrine::Index>()),
        php(),
        Some(s.require::<swlsp_shopware_dal::Index>()),
    )));
    add(analyzer(diagnostics::AssetAnalyzer::new(
        Some(s.require::<swlsp_asset::Index>()),
        php(),
    )));
    add(new_event(
        Some(s.require::<swlsp_event::Index>()),
        php(),
        Some(services.clone()),
    ));
    add(analyzer(diagnostics::MessengerAnalyzer::new(php())));
    add(analyzer(diagnostics::SerializerAnalyzer::new(
        Some(s.require::<swlsp_serializer::Index>()),
        php(),
    )));
    add(analyzer(diagnostics::ValidationAnalyzer::new(php())));
    add(analyzer(diagnostics::DuplicateAnalyzer::new()));
    add(analyzer(diagnostics::Project::new(
        diagnostics::RouteRedefinedAnalysis::new(Some(routes.clone())),
    )));
    add(new_controller(Some(routes), Some(services.clone()), php()));
    let client = server.server.downgrade();
    add(analyzer(
        diagnostics::ServiceAnalyzer::new(Some(services.clone()), php())
            .with_notice(move |message| client.notice(message)),
    ));
    add(analyzer(diagnostics::TaggedServiceAnalyzer::new(php())));
    add(analyzer(diagnostics::ContainerConstantAnalyzer::new(php())));
    add(new_service_argument(Some(services), php()));
}
