//! Explicit values returned from Shopware script macros. Each call has its
//! own parameter types and service context, even in a shared include.

use std::rc::Rc;

use swlsp_parser_twig::{query, syntax::*};
use swlsp_php_types::Type;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt as _};

use crate::context::{call_argument, hop, macro_parameter_default};
use crate::inference::{all_known, enter, macro_parameter_names};
use crate::macros::{direct_child, function_name_operand};
use crate::path::{script_file_key, script_include_name};
use crate::template_variable::is_descendant_node;
use crate::{MacroReference, PhpAccessResolver, ScriptContext};

pub(crate) struct Invocation {
    pub declaration: SyntaxNode,
    pub arguments: Vec<Type>,
    pub script: Option<Rc<ScriptContext>>,
}

impl crate::TwigIndexer {
    /// The value returned at a particular call, for presentation on hover.
    pub fn script_macro_call_type(
        &self,
        path: &str,
        root: &SyntaxNode,
        node: &SyntaxNode,
    ) -> Option<Type> {
        if !self.is_app_script(path) {
            return None;
        }
        let call = query::function_call_at(node)?;
        if !function_name_operand(&call).is_some_and(|operand| is_descendant_node(node, &operand)) {
            return None;
        }
        let php = self.php_index();
        let resolver =
            PhpAccessResolver::for_suggestions(php.as_ref(), Some(self)).for_document(root);
        let ty = resolver.expression_type(path, root, Some(&call));
        (!ty.is_unknown()).then_some(ty)
    }
}

impl PhpAccessResolver<'_> {
    pub(crate) fn script_macro_return(
        &self,
        path: &str,
        root: &SyntaxNode,
        call: &SyntaxNode,
        reference: &MacroReference,
    ) -> Option<Type> {
        let _hop = hop()?;
        let [template] = reference.templates.as_slice() else {
            return None;
        };
        let (target, tree) = if *template == script_file_key(path)? {
            (path.to_owned(), root.clone())
        } else {
            let twig = self.twig?;
            let files = twig.get_twig_files_by_rel_path(template).ok()?;
            let [file] = files.as_slice() else {
                return None;
            };
            script_include_name(path, &file.path)?;
            (file.path.clone(), self.caller_root(twig, &file.path)?)
        };
        let mut definitions = query::iterate_nodes(&tree, &[TWIG_MACRO]).filter(|node| {
            direct_child(node, TWIG_MACRO_STARTING_BLOCK)
                .and_then(|start| start.child_token_of_kind(TK_WORD))
                .is_some_and(|token| swlsp_textutil::eq_ignore_case(token.text(), &reference.name))
        });
        let declaration = definitions.next()?;
        let mut returns = Vec::new();
        if definitions.next().is_some()
            || !collect_returns(&direct_child(&declaration, BODY)?, &mut returns)?
        {
            return None;
        }

        let mut callee = self.in_template(&target, &tree);
        // Two calls to the same macro can assign different types to the
        // same local. This also applies when the target is _self.
        callee.bindings = Rc::default();
        let script = self.script_context(path, call);
        callee.invocation = Some(Rc::new(Invocation {
            declaration: declaration.clone(),
            arguments: Vec::new(),
            script: script.clone(),
        }));
        let arguments = macro_parameter_names(&declaration)
            .iter()
            .enumerate()
            .map(|(index, name)| {
                if let Some(value) = call_argument(call, index, name) {
                    self.expression_type(path, root, Some(&value))
                } else if let Some(default) = macro_parameter_default(&declaration, index) {
                    callee.expression_type(&target, &tree, Some(&default))
                } else {
                    Type::null()
                }
            })
            .collect();
        callee.invocation = Some(Rc::new(Invocation {
            declaration,
            arguments,
            script,
        }));
        Some(all_known(
            returns
                .iter()
                .map(|value| callee.expression_type(&target, &tree, Some(value)))
                .collect(),
        ))
    }
}

/// Collect reachable values and report whether every path returns. A bare
/// return or fallthrough can yield rendered output instead of a value.
fn collect_returns(body: &SyntaxNode, values: &mut Vec<SyntaxNode>) -> Option<bool> {
    let _level = enter()?;
    for node in body.children() {
        match node.kind() {
            SHOPWARE_RETURN => {
                values.push(direct_child(&node, TWIG_EXPRESSION)?);
                return Some(true);
            }
            TWIG_IF | TWIG_FOR => {
                // A loop may be empty or exit early. Still collect the
                // possible values returned from the body and its else.
                let mut complete =
                    node.kind() == TWIG_IF && direct_child(&node, TWIG_ELSE_BLOCK).is_some();
                for branch in node.children().filter(|n| n.kind() == BODY) {
                    complete &= collect_returns(&branch, values)?;
                }
                if complete {
                    return Some(true);
                }
            }
            TWIG_WITH | TWIG_AUTOESCAPE | TWIG_SANDBOX | TWIG_APPLY => {
                if let Some(inner) = direct_child(&node, BODY)
                    && collect_returns(&inner, values)?
                {
                    return Some(true);
                }
            }
            SHOPWARE_SILENT_FEATURE_CALL => {
                if let Some(inner) = direct_child(&node, BODY) {
                    collect_returns(&inner, values)?;
                }
            }
            SHOPWARE_LOOP_CONTROL => return Some(false),
            TWIG_MACRO => {}
            _ => {
                if contains_return(&node) {
                    return None;
                }
            }
        }
    }
    Some(false)
}

fn contains_return(node: &SyntaxNode) -> bool {
    for child in node.children() {
        match child.kind() {
            SHOPWARE_RETURN => return true,
            TWIG_MACRO => continue,
            _ => {
                if contains_return(&child) {
                    return true;
                }
            }
        }
    }
    false
}
