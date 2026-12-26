//! Completion of the type of a parameter declaration.

use std::collections::HashSet;

use swlsp_lsp_protocol::{CompletionItem, CompletionItemKind, TextEdit};
use swlsp_parser_php::query;
use swlsp_parser_php::syntax::{
    PHP_ATTRIBUTE_GROUP, PHP_METHOD_DECLARATION, PHP_PARAMETER, PHP_PARAMETER_LIST,
    TK_CLOSE_BRACKET, TK_CLOSE_PAREN, TK_COMMA, TK_KEYWORD, TK_OPEN_PAREN,
};
use swlsp_php::PhpContext;
use swlsp_php_resolver::MemberResolver;
use swlsp_php_semantic::SymbolKind;
use swlsp_php_types::{Kind as TypeKind, Type};
use swlsp_syntax::{LineIndex, SyntaxNode, SyntaxNodeExt, SyntaxToken, TextSize};
use swlsp_textutil::lowercase;

use crate::completion_imports::GlobalCompletionContext;
use crate::diagnostics::enclosing_class;
use crate::helpers::range_from_text;

const BUILTIN_TYPES: &[&str] = &[
    "array", "bool", "callable", "false", "float", "int", "iterable", "mixed", "null", "object",
    "string", "true",
];

/// The cursor stands where a parameter declares its type.
pub(crate) struct ParameterTypePosition {
    list: SyntaxNode,
    /// Lowercased names of the types an overridden declaration gives this
    /// parameter.
    expected: HashSet<String>,
}

impl ParameterTypePosition {
    /// `name_start` is where the name being typed begins, or the cursor when
    /// nothing is typed yet.
    pub(crate) fn at(context: &PhpContext, root: &SyntaxNode, name_start: u32) -> Option<Self> {
        let list = parameter_list_expecting_type(&previous_token(root, name_start)?)?;
        let expected = expected_types(context, &list, name_start);
        Some(ParameterTypePosition { list, expected })
    }

    /// Whether a declaration of this kind is a type. Traits are not.
    pub(crate) fn accepts(&self, kind: SymbolKind) -> bool {
        matches!(
            kind,
            SymbolKind::Class | SymbolKind::Interface | SymbolKind::Enum
        )
    }

    /// Lists the types the overridden declaration uses before all others.
    pub(crate) fn sort_text(&self, name: &str, fallback: String) -> String {
        let name = lowercase(name.trim_matches('\\'));
        if self.expected.contains(&name) {
            format!("05-{name}")
        } else {
            fallback
        }
    }

    pub(crate) fn builtin_items(
        &self,
        completion: &GlobalCompletionContext<'_>,
        line_index: &LineIndex,
    ) -> Vec<CompletionItem> {
        if completion.explicitly_scoped {
            return Vec::new();
        }
        let range = range_from_text(line_index, completion.replacement);
        let in_class = query::class_at(&self.list).is_some();
        BUILTIN_TYPES
            .iter()
            .copied()
            .chain(in_class.then_some("self"))
            .map(|name| CompletionItem {
                label: name.to_owned(),
                kind: Some(CompletionItemKind::KEYWORD),
                sort_text: self.sort_text(name, completion.builtin_sort_text(name)),
                text_edit: Some(TextEdit::new(range, name)),
                ..CompletionItem::default()
            })
            .collect()
    }
}

/// The last token before `offset` that is not trivia. Looked up by offset,
/// because `prev_token` stops at the empty parameter of an unfinished list.
fn previous_token(root: &SyntaxNode, mut offset: u32) -> Option<SyntaxToken> {
    loop {
        let token = root.token_at(TextSize::from(offset.checked_sub(1)?))?;
        if !token.kind().is_trivia() {
            return Some(token);
        }
        offset = token.text_range().start().into();
    }
}

/// The parameter list in which a type follows `previous`: at the start of a
/// parameter, after its attributes and modifiers, or inside a composite type.
fn parameter_list_expecting_type(previous: &SyntaxToken) -> Option<SyntaxNode> {
    let parent = previous.parent()?;
    let kind = previous.kind();
    let expects_type = match parent.kind() {
        PHP_PARAMETER_LIST => matches!(kind, TK_OPEN_PAREN | TK_COMMA),
        // The parenthesis closes `private(set)`.
        PHP_PARAMETER => matches!(kind, TK_KEYWORD | TK_CLOSE_PAREN),
        PHP_ATTRIBUTE_GROUP => kind == TK_CLOSE_BRACKET,
        parent => query::is_type_node(parent) && kind != TK_CLOSE_PAREN,
    };
    if !expects_type {
        return None;
    }
    // Only attributes and types may lie between the token and the list, so
    // return types, properties and default values do not count.
    parent
        .ancestors()
        .find(|node| {
            !matches!(node.kind(), PHP_PARAMETER | PHP_ATTRIBUTE_GROUP)
                && !query::is_type_node(node.kind())
        })
        .filter(|node| node.kind() == PHP_PARAMETER_LIST)
}

fn expected_types(context: &PhpContext, list: &SyntaxNode, offset: u32) -> HashSet<String> {
    let mut expected = HashSet::new();
    let Some(method) = list
        .parent()
        .filter(|parent| parent.kind() == PHP_METHOD_DECLARATION)
    else {
        return expected;
    };
    let snapshot = &context.snapshot;
    let Some(class) = enclosing_class(&context.document, snapshot, offset)
        .and_then(|class| snapshot.symbol_view(class.id.as_str()))
    else {
        return expected;
    };
    let index = list
        .children_with_tokens()
        .filter_map(|child| child.into_token())
        .take_while(|token| u32::from(token.text_range().start()) < offset)
        .filter(|token| token.kind() == TK_COMMA)
        .count();
    let resolver = MemberResolver::new(snapshot);
    let mut overridden = resolver.hierarchy_views(class);
    overridden.retain(|owner| owner.id() != class.id());
    for declaration in resolver.method_declarations_in(&overridden, &query::method_name(&method)) {
        if let Some(parameter) = declaration.materialize_stored().parameters.get(index) {
            collect_type_names(&parameter.native_type, &mut expected);
        }
    }
    expected
}

fn collect_type_names(ty: &Type, names: &mut HashSet<String>) {
    match ty.kind() {
        TypeKind::Unknown | TypeKind::Error => {}
        TypeKind::Union | TypeKind::Intersection => {
            for part in ty.arguments() {
                collect_type_names(part, names);
            }
        }
        TypeKind::Object if !ty.name().is_empty() => {
            names.insert(lowercase(ty.name().trim_matches('\\')));
        }
        kind => {
            names.insert(kind.to_string());
        }
    }
}
