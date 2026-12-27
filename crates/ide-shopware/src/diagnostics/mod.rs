//! Analyzers of the Shopware DAL, App Script and snippet domain.

mod shopware;

pub use shopware::*;
pub(crate) use shopware::{
    SNIPPET_FILE_MISSING_CODE, is_snippet_file, main_snippet_file, pair_key, pair_value, pairs,
    root_object, translated_snippet_files,
};
// The shared analyzer contract, so the analyzers find it beside themselves.
#[allow(unused_imports)]
pub(crate) use swlsp_ide_php_support::diagnostics::*;
