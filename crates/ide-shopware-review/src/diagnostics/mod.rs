//! Analyzers of the Shopware Store review and API contract domain.

mod shopware;

pub use shopware::*;
// The shared analyzer contract, so the analyzers find it beside themselves.
#[allow(unused_imports)]
pub(crate) use swlsp_ide_php_support::diagnostics::*;
