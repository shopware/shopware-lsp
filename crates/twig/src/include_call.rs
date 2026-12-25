//! Statically inspectable Twig template calls. A dynamic key or a computed
//! variables map can supply or overwrite any input, so leave the call alone.

use std::collections::HashSet;

use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax::*;
use swlsp_php_types::Type;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

use crate::context::call_argument;
use crate::macros::direct_child;
use crate::template_variable::static_hash_key;
use crate::{PhpAccessResolver, TypesTagDeclaration};

pub struct IncludeCall {
    pub literal: SyntaxNode,
    pub isolated: bool,
    pub arguments: Vec<HashArgument>,
    header: SyntaxNode,
    hash: Option<SyntaxNode>,
}

/// A named value shared by include and component argument maps.
pub struct HashArgument {
    pub name: String,
    pub range: TextRange,
    pub value: Option<SyntaxNode>,
    pub(crate) key: SyntaxNode,
}

pub fn include_calls(root: &SyntaxNode) -> impl Iterator<Item = IncludeCall> + '_ {
    twigquery::iterate_nodes(
        root,
        &[
            TWIG_INCLUDE,
            SHOPWARE_TWIG_SW_INCLUDE,
            TWIG_EMBED_STARTING_BLOCK,
            TWIG_FUNCTION_CALL,
        ],
    )
    .filter_map(IncludeCall::parse)
    .filter(|call| call.isolated || call.hash.is_some())
}

pub fn closed_tag(node: &SyntaxNode) -> bool {
    node.last_token().is_some_and(|token| {
        matches!(
            token.kind(),
            TK_PERCENT_CURLY | TK_MINUS_PERCENT_CURLY | TK_TILDE_PERCENT_CURLY
        )
    })
}

impl IncludeCall {
    pub(crate) fn parse(header: SyntaxNode) -> Option<Self> {
        let (target, variables, isolated) = if header.kind() == TWIG_FUNCTION_CALL {
            if !twigquery::function_name(&header)
                .is_some_and(|name| name.eq_ignore_ascii_case("include"))
            {
                return None;
            }
            let args = direct_child(&header, TWIG_ARGUMENTS)?;
            args.child_token_of_kind(TK_CLOSE_PARENTHESIS)?;
            let isolated = call_argument(&header, 2, "with_context")
                .and_then(|expr| direct_child(&expr, TWIG_LITERAL_BOOLEAN))
                .is_some_and(|value| value.child_token_of_kind(TK_FALSE).is_some());
            (
                call_argument(&header, 0, "template")?,
                call_argument(&header, 1, "variables"),
                isolated,
            )
        } else {
            if !closed_tag(&header) {
                return None;
            }
            let variables = match direct_child(&header, TWIG_INCLUDE_WITH) {
                Some(with) => Some(direct_child(&with, TWIG_EXPRESSION)?),
                None => None,
            };
            (
                direct_child(&header, TWIG_EXPRESSION)?,
                variables,
                header.child_token_of_kind(TK_ONLY).is_some(),
            )
        };
        let literal = direct_child(&target, TWIG_LITERAL_STRING)?;
        if !twigquery::string_is_static(&literal)
            || header.descendants().any(|node| node.kind() == ERROR)
        {
            return None;
        }
        let hash = match variables {
            Some(variables) => Some(direct_child(&variables, TWIG_LITERAL_HASH)?),
            None => None,
        };
        let arguments = match &hash {
            Some(hash) => hash_arguments(hash)?,
            None => Vec::new(),
        };
        Some(Self {
            literal,
            isolated,
            arguments,
            header,
            hash,
        })
    }

    /// Insert before the first pair, keeping indentation and a trailing comma.
    pub fn insertion(&self, source: &str, name: &str) -> Option<(TextSize, String)> {
        let pair = format!("{name}: {name}");
        if let Some(hash) = &self.hash {
            return hash_insertion(hash, source, name);
        }
        if self.header.kind() == TWIG_FUNCTION_CALL {
            let args = direct_child(&self.header, TWIG_ARGUMENTS)?;
            let last = twigquery::list_items(&args).last()?;
            let separator = if last.child_token_of_kind(TK_EQUAL).is_some() {
                "="
            } else {
                ": "
            };
            return Some((
                last.text_range().end(),
                format!(", variables{separator}{{{pair}}}"),
            ));
        }
        let only = self.header.child_token_of_kind(TK_ONLY)?;
        Some((only.text_range().start(), format!("with {{{pair}}} ")))
    }
}

/// Static, unambiguous named arguments, including Twig's shorthand keys.
/// Spreads, dynamic keys and incomplete or duplicate pairs invalidate the map.
pub fn hash_arguments(hash: &SyntaxNode) -> Option<Vec<HashArgument>> {
    let mut arguments = Vec::new();
    hash.child_token_of_kind(TK_CLOSE_CURLY)?;
    let items = direct_child(hash, TWIG_LITERAL_HASH_ITEMS)?;
    let mut names = HashSet::new();
    for pair in twigquery::list_items(&items) {
        let key = direct_child(&pair, TWIG_LITERAL_HASH_KEY)?;
        let (name, range) = static_hash_key(&key)?;
        let value = direct_child(&pair, TWIG_EXPRESSION);
        if !names.insert(name.clone())
            || (value.is_none()
                && (pair.child_token_of_kind(TK_COLON).is_some()
                    || key.child_token_of_kind(TK_WORD).is_none()))
        {
            return None;
        }
        arguments.push(HashArgument {
            name,
            range,
            key,
            value,
        });
    }
    Some(arguments)
}

pub fn hash_insertion(hash: &SyntaxNode, source: &str, name: &str) -> Option<(TextSize, String)> {
    let pair = format!("{name}: {name}");
    let items = direct_child(hash, TWIG_LITERAL_HASH_ITEMS)?;
    let start = hash.child_token_of_kind(TK_OPEN_CURLY)?.text_range().end();
    if let Some(first) = twigquery::list_items(&items).next() {
        let at = first.range_trimmed_trivia().start();
        let padding = source.get(usize::from(start)..usize::from(at))?;
        let separator = if padding.contains('\n') && padding.trim().is_empty() {
            padding
        } else {
            " "
        };
        return Some((at, format!("{pair},{separator}")));
    }
    Some((start, pair))
}

impl TypesTagDeclaration {
    pub fn parsed_type(&self) -> Option<Type> {
        crate::php_access::parse_twig_annotation_type(&self.ty)
    }
}

impl PhpAccessResolver<'_> {
    pub fn include_argument_type(
        &self,
        path: &str,
        root: &SyntaxNode,
        argument: &HashArgument,
    ) -> Type {
        match &argument.value {
            Some(value) => self.expression_type(path, root, Some(value)),
            None => self.name_type_at(path, root, &argument.key, &argument.name),
        }
    }

    pub fn can_forward_input(
        &self,
        path: &str,
        root: &SyntaxNode,
        anchor: &SyntaxNode,
        name: &str,
        expected: &Type,
    ) -> bool {
        if anchor
            .ancestors()
            .any(|ancestor| ancestor.kind() == TWIG_MACRO)
            && !self
                .visible_variable_names(path, root, anchor)
                .contains(name)
        {
            return false;
        }
        self.compatible_include_value(path, root, anchor, name, expected)
            .is_some()
    }

    /// Use strict assignability for suggested values. A union must be safe on
    /// every remaining path, even if a possible match silences a diagnostic.
    pub fn compatible_include_value(
        &self,
        path: &str,
        root: &SyntaxNode,
        anchor: &SyntaxNode,
        name: &str,
        expected: &Type,
    ) -> Option<Type> {
        use swlsp_php_types::Kind;
        if !crate::dump_type::is_identifier(name) {
            return None;
        }
        let macro_node = anchor.ancestors().find(|a| a.kind() == TWIG_MACRO);
        let optional = self.declarations_for(root).get(name).is_some_and(|d| {
            d.optional
                && match &macro_node {
                    Some(scope) => scope.text_range().contains_range(d.name_range),
                    None => !root
                        .node_at(d.name_range.start())
                        .is_some_and(|n| n.ancestors().any(|a| a.kind() == TWIG_MACRO)),
                }
        });
        let actual = self.name_type_at(path, root, anchor, name);
        let actual = self.guarded_name_at(root, anchor, name, actual, optional)?;
        if matches!(
            actual.kind(),
            Kind::Unknown | Kind::Mixed | Kind::Never | Kind::Error | Kind::Void
        ) {
            return None;
        }
        self.snapshot()
            .relations()
            .is_assignable_to(&actual, expected)
            .then_some(actual)
    }
}
