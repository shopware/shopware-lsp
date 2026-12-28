//! Static CSS classes (SCSS declarations and markup usages), SCSS variables
//! and SCSS mixins.

mod classes;
mod index;
mod mixins;
mod model;
mod variable_scopes;
mod variables;

pub use classes::{class_at, class_declarations, class_usages};
pub use index::Index;
pub use mixins::{
    ArgumentMismatch, MixinAnalysis, MixinArgument, MixinDefinition, MixinDefinitionCatalog,
    MixinInclude, MixinParameter, MixinUsage, MixinUsageCatalog, StyleArea, analyze_mixins,
    argument_mismatches, is_module_file, module_namespaces, shares_style_area,
};
pub use model::{ByteRange, ClassCatalog, ClassOccurrence, ClassOccurrenceKind, SourcePosition};
pub use variable_scopes::{
    LocalVariable, ResolvedVariable, VariableResolution, VariableTarget, resolve_variables,
};
pub use variables::{
    VariableAnalysis, VariableCatalog, VariableOccurrence, VariableOccurrenceKind,
    analyze_variables, normalize_variable_name, theme_variables,
};
