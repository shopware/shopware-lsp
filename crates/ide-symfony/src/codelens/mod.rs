//! Code lenses of the symfony domain.

mod console_command;
mod controller_related;
mod php_service;
mod route_endpoint;
mod route_resource;
mod service_related;
mod symfony_config;

pub use console_command::{ConsoleCommandCodeLensProvider, RUN_SYMFONY_COMMAND_ID};
pub use controller_related::ControllerRelatedCodeLensProvider;
pub use php_service::PhpServiceCodeLensProvider;
pub use route_endpoint::RouteEndpointCodeLensProvider;
pub use route_resource::RouteResourceCodeLensProvider;
pub use service_related::ServiceRelatedCodeLensProvider;
pub use symfony_config::SymfonyConfigCodeLensProvider;

#[cfg(test)]
mod tests;
