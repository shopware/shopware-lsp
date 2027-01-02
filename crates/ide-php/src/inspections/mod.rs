//! Inspections of the PHP domain.

pub(crate) mod help;
mod php_imports;
mod use_constant;
mod useless_variable;

pub use php_imports::{UNUSED_IMPORT_FIX_ID, new_php_imports};
pub(crate) use use_constant::new_use_constant;
pub(crate) use useless_variable::UselessVariable;

// The shared inspection contract, so the inspections find it beside themselves.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::inspections::*;
