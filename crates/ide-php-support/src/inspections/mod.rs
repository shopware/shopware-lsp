//! PHP quick fixes shared across diagnostic domains.

pub mod class_constant;
pub mod php_method;

pub use class_constant::{CLASS_CONSTANT_FIX_ID, ClassConstantFix, class_constant_bound_fixes};
pub use php_method::{PhpMethodFix, PhpMethodParameter, PhpMethodPayload};
