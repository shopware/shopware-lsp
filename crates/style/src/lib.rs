//! Static CSS classes (SCSS declarations and markup usages), SCSS variables,
//! mixins and functions.

mod callables;
mod classes;
mod index;
mod model;
mod selectors;
mod variable_scopes;
mod variables;

pub use callables::{
    ArgumentMismatch, Call, CallArgument, CallCatalog, CallUsage, Callable, CallableAnalysis,
    CallableCatalog, CallableKind, CallableParameter, StyleArea, analyze_callables,
    argument_mismatches, is_module_file, is_native_function, module_namespaces, shares_style_area,
};
pub use classes::{class_at, class_declarations, class_usages};
pub use index::Index;
pub use model::{ByteRange, ClassCatalog, ClassOccurrence, ClassOccurrenceKind, SourcePosition};
pub use selectors::{
    ExtendTarget, extend_targets, generated_classes, literal_length, matches_generated,
};
pub use variable_scopes::{
    LocalVariable, ResolvedVariable, VariableResolution, VariableTarget, resolve_variables,
};
pub use variables::{
    VariableAnalysis, VariableCatalog, VariableOccurrence, VariableOccurrenceKind,
    analyze_variables, normalize_variable_name, theme_variables,
};
