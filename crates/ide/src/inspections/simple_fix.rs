//! Single-trait adapter for custom rewrite quick fixes.
//!
//! Implement [`SimpleRewriteFix`] and wrap with [`simple_fix`] instead of
//! writing boilerplate [`QuickFix`] + [`RewriteQuickFix`] pairs.

use std::sync::Arc;

use serde::de::DeserializeOwned;
use swlsp_lsp::{BoxError, Context, FixContext, FixId, FixPresentation, QuickFix, RewriteQuickFix};
use swlsp_rewrite::WorkspacePlan;

/// A typed structural rewrite quick fix.
pub trait SimpleRewriteFix: Send + Sync + 'static {
    type Payload: DeserializeOwned + Default;

    fn id(&self) -> &'static str;

    /// `Ok(None)` when the fix is not offered for `payload`.
    fn present(
        &self,
        ctx: &Context,
        fix: &FixContext,
        payload: &Self::Payload,
    ) -> Result<Option<FixPresentation>, BoxError>;

    /// Whether this fix can participate in "Fix all in file".
    fn supports_fix_all(&self) -> bool {
        true
    }

    fn build(
        &self,
        ctx: &Context,
        fix: &FixContext,
        payload: Self::Payload,
    ) -> Result<WorkspacePlan, BoxError>;
}

/// Adapts a [`SimpleRewriteFix`] to [`QuickFix`] + [`RewriteQuickFix`].
pub struct SimpleFixAdapter<T>(pub T);

impl<T: SimpleRewriteFix> QuickFix for SimpleFixAdapter<T> {
    fn id(&self) -> FixId {
        FixId::from(self.0.id())
    }

    fn present(
        &self,
        ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        let payload: T::Payload = fix.fix_payload()?;
        self.0.present(ctx, fix, &payload)
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl<T: SimpleRewriteFix> RewriteQuickFix for SimpleFixAdapter<T> {
    fn supports_fix_all(&self) -> bool {
        self.0.supports_fix_all()
    }

    fn build(&self, ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        let payload: T::Payload = fix.fix_payload()?;
        self.0.build(ctx, fix, payload)
    }
}

/// Wraps a [`SimpleRewriteFix`] into a registerable [`QuickFix`].
pub fn simple_fix<T: SimpleRewriteFix>(fix: T) -> Arc<dyn QuickFix> {
    Arc::new(SimpleFixAdapter(fix))
}
