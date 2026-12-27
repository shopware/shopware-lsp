//! Pure Twig syntax models, path helpers, PHP extension/global/token-parser
//! extractors, macro declarations, guards, test expressions, and security rules.
//!
//! Stateless over syntax trees — no SQLite store or [`swlsp_twig::TwigIndexer`].

use std::cmp::Ordering;

use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::PHP_USE_DECLARATION;
use swlsp_parser_twig::syntax::{TWIG_ACCESSOR, TWIG_LITERAL_NAME, TWIG_OPERAND};
use swlsp_php_resolver::NameContext;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt as _};

/// File-scoped PHP class name resolver built from namespace and `use` declarations.
#[derive(Clone, Debug)]
pub(crate) struct NameResolver {
    context: NameContext,
}

impl NameResolver {
    pub(crate) fn new(root: &SyntaxNode) -> Self {
        let mut context = NameContext::new(&phpquery::namespace(root));
        phpquery::visit(root, &[PHP_USE_DECLARATION], |declaration| {
            context.add_use_declaration(&declaration.text_string());
            true
        });
        Self { context }
    }

    pub(crate) fn resolve(&self, name: &str) -> String {
        self.context.resolve_class(name)
    }
}

pub mod documentation;
pub mod enum_reference;
pub mod extension_parser;
pub mod global;
pub mod guard;
pub mod macros;
pub mod path;
pub mod security;
pub mod test_expression;
pub mod token_parser;

pub use swlsp_syntax::DocumentMemo;

/// Case-insensitive ordering with an ASCII fast path.
pub fn compare_fold(left: &str, right: &str) -> Ordering {
    if left.is_ascii() && right.is_ascii() {
        let l = left.bytes().map(|b| b.to_ascii_lowercase());
        let r = right.bytes().map(|b| b.to_ascii_lowercase());
        return l.cmp(r);
    }
    swlsp_textutil::lowercase(left).cmp(&swlsp_textutil::lowercase(right))
}

pub fn accessor_member_name_node(accessor: &SyntaxNode) -> Option<SyntaxNode> {
    if accessor.kind() != TWIG_ACCESSOR {
        return None;
    }
    let operands: Vec<SyntaxNode> = accessor
        .children()
        .filter(|child| child.kind() == TWIG_OPERAND)
        .collect();
    operands
        .get(1)?
        .children()
        .find(|child| child.kind() == TWIG_LITERAL_NAME)
}

pub fn is_script_path(path: &str) -> bool {
    swlsp_appscript::script_path(&path::to_slash(path)).is_some()
}
