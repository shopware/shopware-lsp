//! Versioned shopware-rector analyzers and the Criteria ID-filter analyzer.

mod migration;

pub use migration::*;
// The shared analyzer contract, so the analyzers find it beside themselves.
#[allow(unused_imports)]
pub(crate) use swlsp_ide_php_support::diagnostics::*;
