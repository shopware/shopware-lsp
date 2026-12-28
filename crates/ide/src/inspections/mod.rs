//! Diagnostic inspections.
//!
//! An inspection declares its languages and every diagnostic code it can emit,
//! runs one or more [`ProblemAnalyzer`]s from [`crate::diagnostics`] and binds
//! quick fixes to each problem while it is reported.

pub mod edit;
pub mod inspection;
pub mod range;
mod removal;
pub mod rewrite_node;
pub mod simple_fix;
pub mod suggestion;

pub use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer};
pub use edit::{
    EDIT_FIX_ID, EditFix, EditPlan, ProblemEditExt, REVALIDATED_EDIT_FIX_ID, SourceEdit,
    SourceEditPayload,
};
pub use inspection::{
    AnalyzerInspection, BindProblems, BoundInspection, UndeclaredProblemError, analyzer_inspection,
    diagnostic_payload, extend_with_standard_fixes, new_analyzer_inspection,
    new_definition_inspection, resolve_anchor,
};
pub use range::{InvertedRangeError, protocol_text_range};
pub use rewrite_node::{
    REWRITE_NODE_FIX_ID, RewriteNodeFix, rewrite_node_bound_fixes, rewrite_node_fix,
};
pub use simple_fix::{SimpleFixAdapter, SimpleRewriteFix, simple_fix};
pub use suggestion::{SUGGESTION_FIX_ID, SuggestionFix, suggestion_bound_fixes, suggestion_fix};

pub mod test_support;
#[cfg(test)]
mod tests;
