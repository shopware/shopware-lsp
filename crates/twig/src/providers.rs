//! Narrow cross-domain lookup traits injected by the composition root so
//! `swlsp-twig` does not depend on `swlsp-symfony`.

use swlsp_indexer::Result;
use swlsp_syntax::TextRange;

/// One Twig global declared in the Symfony service container.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContainerGlobal {
    pub name: String,
    pub value: String,
    pub service_id: String,
    pub path: String,
    pub range: TextRange,
}

/// Class or alias target of one indexed Symfony service.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServiceTarget {
    pub class: String,
    pub alias_target: String,
}

/// Symfony service container facts consumed by [`crate::TwigIndexer`].
pub trait ServiceProvider: Send + Sync {
    fn revision(&self) -> u64;
    fn twig_globals(&self) -> Vec<ContainerGlobal>;
    fn service_by_id(&self, id: &str) -> Result<Option<ServiceTarget>>;
    fn services_by_tag(&self, tag: &str) -> Result<Vec<String>>;
}

/// Name and path of a route targeting a controller method.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RouteTarget {
    pub name: String,
    pub path: String,
}

/// Symfony route facts consumed by [`crate::TwigIndexer`].
pub trait RouteProvider: Send + Sync {
    fn revision(&self) -> u64;
    fn routes_for_controller(&self, controller: &str) -> Result<Vec<RouteTarget>>;
}
