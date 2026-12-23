//! Registered Shopping Experiences slots are defaults, not contracts. Only
//! interactive suggestions can use them to specialize a storefront block.
use crate::inference::{arrow_parameter_names, scoped_hash_binding};
use crate::macros::{direct_child, literal_name};
use crate::{LoopBinding, PhpAccessResolver, TwigIndexer};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use swlsp_parser_twig::{query, syntax::*};
use swlsp_php_types::Type;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt as _, TextRange};

const BLOCK: &str = r"Shopware\Core\Content\Cms\Aggregate\CmsBlock\CmsBlockEntity";

pub struct CmsBlock {
    pub name: String,
    pub path: String,
    pub live_source: Option<Arc<str>>,
    pub slots: BTreeMap<String, CmsBlockSlot>,
}

pub struct CmsBlockSlot {
    pub element: String,
    pub range: TextRange,
}

pub struct CmsSlotArgument {
    pub block: Rc<CmsBlock>,
    pub name: String,
    pub range: TextRange,
}

impl CmsSlotArgument {
    pub fn slot(&self) -> Option<&CmsBlockSlot> {
        self.block.slots.get(&self.name)
    }
}

impl PhpAccessResolver<'_> {
    fn block_registration(&self, path: &str) -> Option<Rc<CmsBlock>> {
        if !self.lenient || !path.contains("cms-block-") {
            return None;
        }
        let cache = &self.cross.blocks;
        if let Some(registration) = cache.borrow().get(path) {
            return registration.clone();
        }
        let block = self
            .template_names(path)
            .iter()
            .find_map(|name| {
                crate::path::without_bundle(name)
                    .strip_prefix("storefront/block/cms-block-")?
                    .strip_suffix(".html.twig")
            })
            .and_then(|kind| self.twig?.cms_block(kind))
            .map(Rc::new);
        cache.borrow_mut().insert(path.to_owned(), block.clone());
        block
    }

    pub(crate) fn cms_block_type(&self, path: &str) -> Option<Type> {
        self.block_registration(path)?;
        Some(Type::named(BLOCK, vec![]))
    }

    pub(crate) fn slot_call(
        &self,
        path: &str,
        root: &SyntaxNode,
        call: &SyntaxNode,
    ) -> Option<CmsSlotArgument> {
        if !self.lenient || !path.contains("cms-block-") || call.kind() != TWIG_FUNCTION_CALL {
            return None;
        }
        let mut receiver = crate::narrowing::unwrap(&direct_child(call, TWIG_OPERAND)?);
        for member in ["getSlot", "slots"] {
            if crate::accessor_member_name_node(&receiver)?
                .text_string()
                .trim()
                != member
            {
                return None;
            }
            receiver = crate::narrowing::unwrap(&direct_child(&receiver, TWIG_OPERAND)?);
        }
        if receiver.kind() != TWIG_LITERAL_NAME || literal_name(&receiver).0 != "block" {
            return None;
        }
        let argument = query::function_argument(call, 0)?;
        if argument.kind() == TWIG_NAMED_ARGUMENT
            && argument.child_token_of_kind(TK_WORD)?.text() != "slot"
        {
            return None;
        }
        let literal = query::string_argument(call, 0)?;
        if !query::string_is_static(&literal) || query::function_argument(call, 1).is_some() {
            return None;
        }
        let block = self.block_registration(path)?;
        if self
            .declarations_for(root)
            .get("block")
            .is_some_and(|decl| crate::inference::without_null(&decl.ty).name() != BLOCK)
            || self.has_local_receiver(root, &receiver, "block")
        {
            return None;
        }
        Some(CmsSlotArgument {
            block,
            name: query::string_value(&literal)?,
            range: direct_child(&literal, TWIG_LITERAL_STRING_INNER)?.text_range(),
        })
    }

    fn has_local_receiver(&self, root: &SyntaxNode, node: &SyntaxNode, name: &str) -> bool {
        LoopBinding::enclosing(node, name).is_some()
            || node.ancestors().skip(1).any(|scope| {
                scope.kind() == TWIG_MACRO
                    || scoped_hash_binding(&scope, node, name).is_some()
                    || (scope.kind() == TWIG_ARROW_FUNCTION
                        && arrow_parameter_names(&scope)
                            .iter()
                            .any(|param| param == name))
            })
            || self
                .sets_for(root)
                .get(name)
                .is_some_and(|all| !crate::locals::visible_sets(all, node, name).0.is_empty())
    }

    /// Follow only unambiguous local aliases. Several different slots can
    /// have the very same nullable PHP type, even within one block.
    pub(crate) fn block_slot_receiver(
        &self,
        path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
    ) -> Option<CmsSlotArgument> {
        if !self.lenient || !path.contains("cms-block-") {
            return None;
        }
        let mut value = crate::narrowing::unwrap(&direct_child(accessor, TWIG_OPERAND)?);
        for _ in 0..crate::inference::MAX_DEPTH {
            if value.kind() != TWIG_LITERAL_NAME {
                let arg = self.slot_call(path, root, &value)?;
                arg.slot()?;
                return Some(arg);
            }
            value = crate::narrowing::unwrap(&self.unique_assignment(root, &value)?);
        }
        None
    }
}

impl TwigIndexer {
    /// Only the direct string inside getSlot, including an empty or
    /// unfinished string. The returned span excludes the quotes.
    pub fn cms_slot_argument(
        &self,
        path: &str,
        root: &SyntaxNode,
        node: &SyntaxNode,
    ) -> Option<CmsSlotArgument> {
        if !path.contains("cms-block-") {
            return None;
        }
        let literal = query::literal_string_at(node)?;
        let call = query::function_call_at(&literal)?;
        let arg = PhpAccessResolver::for_suggestions(None, Some(self))
            .for_document(root)
            .slot_call(path, root, &call)?;
        (arg.range == direct_child(&literal, TWIG_LITERAL_STRING_INNER)?.text_range())
            .then_some(arg)
    }
}
