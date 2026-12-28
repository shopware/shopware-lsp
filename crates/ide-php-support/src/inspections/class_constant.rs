//! A fix that replaces a string literal with the class constant that
//! holds its value, importing the class when the file does not yet.
//!
//! The analyzer puts `class` (fully qualified) and `constant` in the problem
//! payload; `class` as the constant name writes `Name::class`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use swlsp_lsp::{
    BoundFix, BoxError, Context, FixContext, FixId, FixPresentation, QuickFix, RewriteQuickFix,
    bind_fix,
};
use swlsp_parser_php::syntax::PHP_STRING;
use swlsp_rewrite::{HandleError, WorkspacePlan};
use swlsp_syntax::{SyntaxElement, SyntaxNodeExt};

use crate::inspections::FixContextPhpExt as _;

pub const CLASS_CONSTANT_FIX_ID: &str = "use-class-constant";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ClassConstantPayload {
    #[serde(default)]
    class: String,
    #[serde(default)]
    constant: String,
}

/// Binds [`ClassConstantFix`] directly on a problem for `class::constant`.
pub fn class_constant_fix(class: impl Into<String>, constant: impl Into<String>) -> BoundFix {
    bind_fix(
        CLASS_CONSTANT_FIX_ID,
        ClassConstantPayload {
            class: class.into(),
            constant: constant.into(),
        },
    )
}

/// The fix of a problem whose payload names a `class` and a `constant`.
pub fn class_constant_bound_fixes(payload: &Map<String, Value>) -> Vec<BoundFix> {
    let field = |name: &str| match payload.get(name) {
        Some(Value::String(value)) => value.clone(),
        _ => String::new(),
    };
    let class = field("class");
    let constant = field("constant");
    if class.is_empty() || constant.is_empty() {
        return Vec::new();
    }
    vec![class_constant_fix(class, constant)]
}

/// Replaces the reported string literal with `Class::CONSTANT`.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClassConstantFix;

fn short_name(class: &str) -> &str {
    class.rsplit('\\').next().unwrap_or(class)
}

impl QuickFix for ClassConstantFix {
    fn id(&self) -> FixId {
        FixId::from(CLASS_CONSTANT_FIX_ID)
    }

    fn present(&self, _: &Context, fix: &FixContext) -> Result<Option<FixPresentation>, BoxError> {
        let payload: ClassConstantPayload = fix.fix_payload()?;
        if payload.class.is_empty() || payload.constant.is_empty() {
            return Ok(None);
        }
        Ok(Some(FixPresentation::quick_fix(format!(
            "Use {}::{}",
            short_name(&payload.class),
            payload.constant
        ))))
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for ClassConstantFix {
    fn build(&self, _: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        let payload: ClassConstantPayload = fix.fix_payload()?;
        let stale = || -> BoxError { Box::new(HandleError::Stale) };
        let SyntaxElement::Node(literal) = fix.resolve_anchor()? else {
            return Err(stale());
        };
        if literal.kind() != PHP_STRING {
            return Err(stale());
        }
        let (mut editor, _) = fix.php_editor()?;
        let reference = editor.class_reference(payload.class.trim_start_matches('\\'))?;
        editor.replace_range(
            literal.range_trimmed_trivia(),
            format!("{reference}::{}", payload.constant),
        )?;
        fix.finish_php_editor(&editor, false)
    }
}
