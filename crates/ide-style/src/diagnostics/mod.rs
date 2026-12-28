//! Analyzers of the SCSS domain.

mod scss_callable;
mod scss_css_variable;
mod scss_extend;
mod scss_import;
mod scss_variable;

pub use scss_callable::{
    SCSS_FUNCTION_INVALID_ARGUMENT_CODE, SCSS_FUNCTION_MISSING_ARGUMENT_CODE,
    SCSS_MIXIN_INVALID_ARGUMENT_CODE, SCSS_MIXIN_MISSING_ARGUMENT_CODE, SCSS_MIXIN_UNKNOWN_CODE,
    ScssCallableAnalyzer,
};
pub use scss_css_variable::{
    SCSS_PREFER_CSS_VARIABLE_CODE, ScssCssVariableAnalyzer, ScssVariableSource,
};
pub use scss_extend::{SCSS_EXTEND_MISSING_CODE, ScssExtendAnalyzer};
pub use scss_import::{
    SCSS_IMPORT_EXTENSION_CODE, SCSS_IMPORT_MISSING_CODE, ScssImportExtensionAnalyzer,
    ScssImportMissingAnalyzer,
};
pub use scss_variable::{
    SCSS_VARIABLE_UNKNOWN_CODE, ScssVariableAnalyzer, ScssVariableDeclarationProvider,
    ScssVariableIndexReadiness,
};
// The shared analyzer contract, so the analyzers find it beside themselves.
#[allow(unused_imports)]
pub(crate) use swlsp_ide::diagnostics::*;
