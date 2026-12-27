//! Completion of the type of a parameter, return value or property.

use std::collections::HashSet;

use swlsp_lsp_protocol::{CompletionItem, CompletionItemKind, TextEdit};
use swlsp_parser_php::query;
use swlsp_parser_php::syntax::{
    PHP_ARROW_FUNCTION, PHP_ATTRIBUTE_GROUP, PHP_BLOCK, PHP_CLASS_BODY, PHP_CLOSURE,
    PHP_FUNCTION_DECLARATION, PHP_METHOD_DECLARATION, PHP_PARAMETER, PHP_PARAMETER_LIST,
    PHP_PROPERTY_HOOK_LIST, TK_AMPERSAND, TK_BACKSLASH, TK_CLOSE_BRACE, TK_CLOSE_BRACKET,
    TK_CLOSE_PAREN, TK_COLON, TK_COMMA, TK_IDENTIFIER, TK_KEYWORD, TK_OPEN_BRACE, TK_OPEN_PAREN,
    TK_PIPE, TK_QUESTION, TK_SEMICOLON,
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
    "array", "bool", "false", "float", "int", "iterable", "mixed", "null", "object", "string",
    "true",
];

/// Where a declaration names its type.
enum Place {
    /// In this parameter list.
    Parameter(SyntaxNode),
    /// The return type of this function-like declaration. `whole` when
    /// nothing of the type precedes the cursor.
    Return { function: SyntaxNode, whole: bool },
    /// A property of the class body around this node.
    Property(SyntaxNode),
}

impl Place {
    fn before(previous: &SyntaxToken) -> Option<Self> {
        if let Some(list) = parameter_list_expecting_type(previous) {
            return Some(Place::Parameter(list));
        }
        if let Some(function) = function_expecting_return_type(previous) {
            let whole = previous.kind() == TK_COLON;
            return Some(Place::Return { function, whole });
        }
        property_expects_type(previous)
            .then(|| previous.parent())
            .flatten()
            .map(Place::Property)
    }

    fn node(&self) -> &SyntaxNode {
        match self {
            Place::Parameter(node) | Place::Property(node) => node,
            Place::Return { function, .. } => function,
        }
    }

    /// The builtin types only some declarations accept.
    fn special_types(&self) -> Vec<&'static str> {
        let in_class = query::class_at(self.node()).is_some();
        let mut names = Vec::new();
        if in_class {
            names.push("self");
        }
        // A property can't be `callable`.
        if !matches!(self, Place::Property(_)) {
            names.push("callable");
        }
        if let Place::Return { whole, .. } = self {
            if in_class {
                names.push("static");
            }
            // Neither can be part of a composite type.
            if *whole {
                names.extend(["never", "void"]);
            }
        }
        names
    }
}

/// The cursor stands where a declaration names its type.
pub(crate) struct DeclaredTypePosition {
    place: Place,
    /// Lowercased names of the types an overridden method declares here.
    expected: HashSet<String>,
}

impl DeclaredTypePosition {
    /// `name_start` is where the name being typed begins, or the cursor when
    /// nothing is typed yet.
    pub(crate) fn at(context: &PhpContext, root: &SyntaxNode, name_start: u32) -> Option<Self> {
        let place = Place::before(&previous_token(root, name_start)?)?;
        let expected = expected_types(context, &place, name_start);
        Some(DeclaredTypePosition { place, expected })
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
        BUILTIN_TYPES
            .iter()
            .copied()
            .chain(self.place.special_types())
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
    // default values do not count.
    parent
        .ancestors()
        .find(|node| {
            !matches!(node.kind(), PHP_PARAMETER | PHP_ATTRIBUTE_GROUP)
                && !query::is_type_node(node.kind())
        })
        .filter(|node| node.kind() == PHP_PARAMETER_LIST)
}

/// The function, method or closure whose return type follows `previous`.
fn function_expecting_return_type(previous: &SyntaxToken) -> Option<SyntaxNode> {
    let parent = previous.parent()?;
    let in_type = query::is_type_node(parent.kind());
    if (in_type && previous.kind() == TK_CLOSE_PAREN) || (!in_type && previous.kind() != TK_COLON) {
        return None;
    }
    parent
        .ancestors()
        .find(|node| !query::is_type_node(node.kind()))
        .filter(|node| {
            matches!(
                node.kind(),
                PHP_FUNCTION_DECLARATION
                    | PHP_METHOD_DECLARATION
                    | PHP_CLOSURE
                    | PHP_ARROW_FUNCTION
            )
        })
}

/// Whether the type of a property follows `previous`. Reads tokens, because an
/// unfinished property such as `private ?` parses as an expression.
fn property_expects_type(previous: &SyntaxToken) -> bool {
    let mut token = previous.clone();
    if matches!(
        token.kind(),
        TK_QUESTION | TK_PIPE | TK_AMPERSAND | TK_OPEN_PAREN
    ) {
        // The part of the type that is already written.
        while !is_property_modifier(&token) {
            if !matches!(
                token.kind(),
                TK_QUESTION
                    | TK_PIPE
                    | TK_AMPERSAND
                    | TK_OPEN_PAREN
                    | TK_CLOSE_PAREN
                    | TK_IDENTIFIER
                    | TK_KEYWORD
                    | TK_BACKSLASH
            ) || token.text().eq_ignore_ascii_case("function")
            {
                return false;
            }
            let Some(before) = token_before(&token) else {
                return false;
            };
            token = before;
        }
    }
    let in_class_body = token
        .parent_ancestors()
        .find(|node| {
            matches!(
                node.kind(),
                PHP_CLASS_BODY | PHP_BLOCK | PHP_PARAMETER_LIST | PHP_PROPERTY_HOOK_LIST
            )
        })
        .is_some_and(|node| node.kind() == PHP_CLASS_BODY);
    if !in_class_body {
        return false;
    }
    let mut modifiers = 0;
    loop {
        let modifier = visibility_of_set(&token).unwrap_or_else(|| token.clone());
        if !is_property_modifier(&modifier) {
            break;
        }
        modifiers += 1;
        let Some(before) = token_before(&modifier) else {
            return false;
        };
        token = before;
    }
    // The modifiers must start a member, unlike the `static` of a closure or
    // the visibility a trait alias gets.
    modifiers > 0
        && matches!(
            token.kind(),
            TK_OPEN_BRACE | TK_CLOSE_BRACE | TK_SEMICOLON | TK_CLOSE_BRACKET
        )
}

/// The visibility keyword of `private(set)`, given its closing parenthesis.
fn visibility_of_set(token: &SyntaxToken) -> Option<SyntaxToken> {
    if token.kind() != TK_CLOSE_PAREN {
        return None;
    }
    let set = token_before(token).filter(|set| set.text().eq_ignore_ascii_case("set"))?;
    let open = token_before(&set).filter(|open| open.kind() == TK_OPEN_PAREN)?;
    token_before(&open)
}

fn is_property_modifier(token: &SyntaxToken) -> bool {
    token.kind() == TK_KEYWORD
        && matches!(
            lowercase(token.text()).as_ref(),
            "public"
                | "protected"
                | "private"
                | "static"
                | "readonly"
                | "var"
                | "final"
                | "abstract"
        )
}

/// The token before `token` that is not trivia.
fn token_before(token: &SyntaxToken) -> Option<SyntaxToken> {
    let root = token.parent_ancestors().last()?;
    previous_token(&root, token.text_range().start().into())
}

fn expected_types(context: &PhpContext, place: &Place, offset: u32) -> HashSet<String> {
    let mut expected = HashSet::new();
    let method = match place {
        Place::Parameter(list) => list.parent(),
        Place::Return { function, .. } => Some(function.clone()),
        Place::Property(_) => None,
    };
    let Some(method) = method.filter(|node| node.kind() == PHP_METHOD_DECLARATION) else {
        return expected;
    };
    let snapshot = &context.snapshot;
    let Some(class) = enclosing_class(&context.document, snapshot, offset)
        .and_then(|class| snapshot.symbol_view(class.id.as_str()))
    else {
        return expected;
    };
    let resolver = MemberResolver::new(snapshot);
    let mut overridden = resolver.hierarchy_views(class);
    overridden.retain(|owner| owner.id() != class.id());
    for declaration in resolver.method_declarations_in(&overridden, &query::method_name(&method)) {
        let declaration = declaration.materialize_stored();
        let ty = match place {
            Place::Parameter(list) => declaration
                .parameters
                .get(parameter_index(list, offset))
                .map(|parameter| &parameter.native_type),
            _ => Some(&declaration.native_type),
        };
        if let Some(ty) = ty {
            collect_type_names(ty, &mut expected);
        }
    }
    expected
}

/// The position of the parameter at `offset`.
fn parameter_index(list: &SyntaxNode, offset: u32) -> usize {
    list.children_with_tokens()
        .filter_map(|child| child.into_token())
        .take_while(|token| u32::from(token.text_range().start()) < offset)
        .filter(|token| token.kind() == TK_COMMA)
        .count()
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
