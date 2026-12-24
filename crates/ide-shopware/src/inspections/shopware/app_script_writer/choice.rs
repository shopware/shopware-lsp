//! Recheck just the anchored writer row against its live definition.
use swlsp_ide::inspections::resolve_anchor;
use swlsp_lsp::{BoxError, Context, FixContext};
use swlsp_rewrite::HandleError;
use swlsp_syntax::{SyntaxElement, TextRange};
use swlsp_twig::{LiteralValue, literal_properties};

use crate::inspections::ChoiceCorrection;
use crate::script_writer::{ScriptWriter, row_target};

pub(in crate::inspections::shopware) fn recheck(
    writer: &ScriptWriter,
    ctx: &Context,
    fix: &FixContext,
    range: TextRange,
    correction: &ChoiceCorrection,
) -> Result<(), BoxError> {
    let SyntaxElement::Node(hash) = resolve_anchor(fix)? else {
        return Err(HandleError::Stale.into());
    };
    let doc = &fix.document;
    let current = || {
        let (target, _) = row_target(ctx, &doc.root()?, &hash)?;
        if target.delete {
            return None;
        }
        let snapshot = writer.snapshot(ctx, doc, std::iter::once(&target))?;
        let owner = snapshot.owner(&target)?;
        let field = owner
            .fields
            .iter()
            .find(|field| field.name == correction.field)?;
        let set = writer
            .catalog
            .options
            .resolve(ctx, field.write_options.as_deref()?);
        if !set.validates(field) {
            return None;
        }
        let properties = literal_properties(&hash)?;
        let (LiteralValue::String(value), actual) = properties.get(&field.name)?.literal()? else {
            return None;
        };
        if actual != range {
            return None;
        }
        let text = doc
            .source()
            .get(usize::from(range.start())..usize::from(range.end()))?;
        ChoiceCorrection::new(&field.name, text, set.correction(&value)?)
    };
    if current().as_ref() != Some(correction) {
        return Err(HandleError::Stale.into());
    }
    Ok(())
}
