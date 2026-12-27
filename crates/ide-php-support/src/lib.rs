//! PHP-specific helpers shared by the PHP-aware IDE domain crates.
//!
//! Kept separate from [`swlsp_ide`] so language-neutral and non-PHP domains
//! (`ide-format`, `ide-style`, `ide-admin`, `ide-admin-diagnostics`) do not
//! depend on the PHP semantic/analysis stack.

pub mod analytics;
pub mod codeaction;
pub mod completion;
pub mod definition;
pub mod diagnostics;
pub mod hover;
pub mod inspections;
pub mod php_signature;
pub mod reference;

use std::sync::Arc;

use swlsp_ide::Services;
use swlsp_php::{LanguageLevels, PhpIndex};

/// Convenience accessors for the PHP services registered on [`Services`].
pub trait ServicesPhpExt {
    /// The workspace PHP index.
    fn php_index(&self) -> PhpIndex;

    /// The PHP index as the optional dependency most providers take.
    fn php(&self) -> Option<PhpIndex> {
        Some(self.php_index())
    }

    /// Per-package PHP syntax minimums derived from indexed `composer.json` manifests.
    fn php_language_levels(&self) -> Arc<LanguageLevels>;
}

impl ServicesPhpExt for Services {
    fn php_index(&self) -> PhpIndex {
        self.value::<PhpIndex>().clone()
    }

    fn php_language_levels(&self) -> Arc<LanguageLevels> {
        self.require::<LanguageLevels>()
    }
}
