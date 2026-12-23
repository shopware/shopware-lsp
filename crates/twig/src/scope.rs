//! Names available at an expression insertion point. Inference resolves the
//! innermost binding for each candidate, including shadowed loop variables.

use std::collections::BTreeSet;

use swlsp_parser_twig::syntax::*;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use crate::PhpAccessResolver;
use crate::inference::{arrow_parameter_names, direct_scoped_hash, macro_parameter_names};
use crate::macros::{direct_child, literal_name};
use crate::template_variable::{direct_hash_keys, is_descendant_node};

impl PhpAccessResolver<'_> {
    pub fn visible_variable_names(
        &self,
        path: &str,
        root: &SyntaxNode,
        anchor: &SyntaxNode,
    ) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        if let Some(twig) = self.twig {
            names.extend(
                twig.global_types()
                    .iter()
                    .filter(|(_, ty)| !ty.is_unknown())
                    .map(|(name, _)| name.clone()),
            );
        }
        names.insert("app".to_owned());
        let sets = self.sets_for(root);
        for (name, bindings) in sets.iter() {
            if !crate::locals::visible_sets(bindings, anchor, name)
                .0
                .is_empty()
            {
                names.insert(name.clone());
            }
        }
        for scope in anchor.ancestors() {
            match scope.kind() {
                TWIG_FOR => {
                    if let Some(body) = direct_child(&scope, BODY)
                        && is_descendant_node(anchor, &body)
                        && let Some(header) = direct_child(&scope, TWIG_FOR_BLOCK)
                    {
                        names.extend(
                            header
                                .children()
                                .filter(|n| n.kind() == TWIG_LITERAL_NAME)
                                .map(|n| literal_name(&n).0),
                        );
                    }
                }
                TWIG_ARROW_FUNCTION => names.extend(arrow_parameter_names(&scope)),
                TWIG_MACRO => {
                    names.extend(macro_parameter_names(&scope));
                    names.extend(
                        self.declarations_for(root)
                            .iter()
                            .filter(|(_, d)| scope.text_range().contains_range(d.name_range))
                            .map(|(name, _)| name.clone()),
                    );
                    return names;
                }
                TWIG_WITH | TWIG_EMBED => {
                    let Some(header) = scope.children().find(|n| {
                        matches!(
                            n.kind(),
                            TWIG_WITH_STARTING_BLOCK | TWIG_EMBED_STARTING_BLOCK
                        )
                    }) else {
                        continue;
                    };
                    if is_descendant_node(anchor, &header) {
                        continue;
                    }
                    if let Some(hash) = direct_scoped_hash(&header) {
                        names.extend(direct_hash_keys(&hash));
                    }
                    if header.child_token_of_kind(TK_ONLY).is_some() {
                        return names;
                    }
                }
                _ => {}
            }
        }
        for (name, declaration) in self.declarations_for(root).iter() {
            let in_macro = root
                .node_at(declaration.name_range.start())
                .is_some_and(|node| node.ancestors().any(|n| n.kind() == TWIG_MACRO));
            if !in_macro {
                names.insert(name.clone());
            }
        }
        if let Some(php) = self.php {
            names.extend(self.rendered_variable_types(php, path).keys().cloned());
        }
        names
    }
}
