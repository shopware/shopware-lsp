//! Entity schema snapshot diagnostics.

mod entity_snapshot;

#[cfg(test)]
mod tests;

pub use entity_snapshot::EntitySnapshotAnalyzer;
// The shared analyzer contract, so the analyzers find it beside themselves.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::diagnostics::*;
