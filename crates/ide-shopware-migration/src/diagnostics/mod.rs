//! Versioned shopware-rector analyzers, the Criteria ID-filter analyzer and the
//! cookie provider analyzer.

mod cookies;
mod migration;

pub(crate) use cookies::{
    COOKIE_PROVIDER_INTERFACE, Provider, is_cookie_decorator, qualified_class_name,
    rewrite_provider,
};
pub use cookies::{CookieProviderAnalyzer, CookieProviderPayload};
pub use migration::*;
// The shared analyzer contract, so the analyzers find it beside themselves.
#[allow(unused_imports)]
pub(crate) use swlsp_ide_php_support::diagnostics::*;
