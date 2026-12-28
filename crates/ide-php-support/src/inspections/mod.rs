//! PHP quick fixes shared across diagnostic domains.

pub mod class_constant;
pub mod php_edit;
pub mod php_method;

pub use class_constant::{
    CLASS_CONSTANT_FIX_ID, ClassConstantFix, class_constant_bound_fixes, class_constant_fix,
};
pub use php_edit::{
    FixContextPhpExt, NodeRef, PHP_EDIT_FIX_ID, PhpEditFix, PhpEditOp, PhpEditPayload, PhpEditPlan,
    PhpSnippet, ProblemPhpEditExt, new_php_inspection, php_analyzer_inspection,
};
pub use php_method::{PhpMethodFix, PhpMethodParameter, PhpMethodPayload};
