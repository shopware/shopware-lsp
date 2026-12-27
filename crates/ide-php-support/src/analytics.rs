//! PHP analytics helpers shared across domain crates.

use std::sync::Arc;

use swlsp_ide::analytics::{BoxError, range_contains, range_len, range_start};
use swlsp_php_semantic::{Symbol, SymbolKind};
use swlsp_syntax::TextRange;

/// One Twig template rendered from PHP source (via `render()` or `#[Template]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderedTemplateRef {
    pub template: String,
    pub range: TextRange,
}

/// Read-only view of indexed Twig templates and PHP render references for
/// Symfony analytics catalogs, decoupling `swlsp-ide-symfony` from `swlsp-twig`.
pub trait TwigTemplateLookup: Send + Sync {
    fn rendered_templates_in(&self, path: &str) -> Result<Vec<RenderedTemplateRef>, BoxError>;
    fn template_file_paths(&self, rel_path: &str) -> Result<Vec<String>, BoxError>;
}

/// Type-erased [`TwigTemplateLookup`] handle registered on [`swlsp_ide::Services`].
#[derive(Clone)]
pub struct TwigTemplates(pub Arc<dyn TwigTemplateLookup>);

/// The innermost method whose body (or declaration) contains `range`.
pub fn enclosing_template_method(symbols: &[Symbol], range: TextRange) -> Option<Symbol> {
    let start = range_start(range);
    let mut best_width = u32::MAX;
    let mut best: Option<&Symbol> = None;
    for symbol in symbols {
        if symbol.kind != SymbolKind::Method {
            continue;
        }
        let container = if range_contains(symbol.body_range, start) {
            symbol.body_range
        } else if range_contains(symbol.range, start) {
            symbol.range
        } else {
            continue;
        };
        if range_len(container) >= best_width {
            continue;
        }
        best = Some(symbol);
        best_width = range_len(container);
    }
    best.cloned()
}
