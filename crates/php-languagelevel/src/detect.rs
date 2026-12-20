use swlsp_parser_php::{query, syntax::*};
use swlsp_syntax::rowan::NodeOrToken;
use swlsp_syntax::{Kind, SyntaxNode, SyntaxNodeExt, SyntaxToken, TextRange};

use crate::Feature;

/// Ties a registered language feature to the syntax that uses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Occurrence {
    pub feature: Feature,
    pub range: TextRange,
}

/// Every version-gated syntax occurrence in source order. No version
/// filtering happens here so diagnostics, completion, code actions, and tests
/// share one classification.
pub fn detect(root: &SyntaxNode) -> Vec<Occurrence> {
    let mut result = Vec::new();
    for element in root.descendants_with_tokens() {
        let node = match element {
            NodeOrToken::Token(token) => {
                token_features(&token, &mut result);
                continue;
            }
            NodeOrToken::Node(node) => node,
        };
        match node.kind() {
            PHP_ANONYMOUS_CLASS => {
                if let Some(range) = direct_keyword_range(&node, "readonly") {
                    push(&mut result, Feature::ReadonlyAnonymous, range);
                }
            }
            PHP_CAST_EXPRESSION => {
                if let Some(token) =
                    child_tokens(&node).find(|token| token.text().eq_ignore_ascii_case("void"))
                {
                    push(&mut result, Feature::VoidCast, token.text_range());
                }
            }
            PHP_STATIC_STATEMENT => static_features(&node, &mut result),
            PHP_ARROW_FUNCTION => push(
                &mut result,
                Feature::ArrowFunctions,
                keyword_range(&node, "fn"),
            ),
            PHP_CLONE_EXPRESSION => {
                if let Some(second) = node
                    .child_node_of_kind(PHP_ARGUMENT_LIST)
                    .and_then(|list| list.children().nth(1))
                {
                    push(
                        &mut result,
                        Feature::CloneWith,
                        second.range_trimmed_trivia(),
                    );
                }
            }
            PHP_TYPE => type_features(&node, &mut result),
            PHP_CATCH_CLAUSE
                if !node.children().any(|c| c.kind() == PHP_VARIABLE)
                    && child_tokens(&node).any(|t| t.kind() == TK_CLOSE_PAREN) =>
            {
                push(
                    &mut result,
                    Feature::NonCapturingCatch,
                    keyword_range(&node, "catch"),
                )
            }
            PHP_ASSIGNMENT_EXPRESSION => {
                if let Some(target) = node
                    .first_child()
                    .filter(|target| target.kind() == PHP_MEMBER_ACCESS)
                    && target
                        .first_child()
                        .is_some_and(|receiver| receiver.kind() == PHP_NAME)
                    && child_tokens(&target).any(|token| token.kind() == TK_OBJECT_OPERATOR)
                {
                    push(
                        &mut result,
                        Feature::ConstantObjectWrite,
                        target.range_trimmed_trivia(),
                    );
                }
            }
            PHP_OBJECT_CREATION => creation_features(&node, &mut result),
            PHP_MEMBER_ACCESS | PHP_SCOPED_ACCESS
                if child_tokens(&node).any(|t| t.kind() == TK_SCOPE_RESOLUTION) =>
            {
                if let Some(brace) = child_tokens(&node).find(|t| t.kind() == TK_OPEN_BRACE) {
                    push(&mut result, Feature::DynamicConstants, brace.text_range());
                }
            }
            PHP_ATTRIBUTE_GROUP => push(
                &mut result,
                if node
                    .parent()
                    .is_some_and(|p| p.kind() == PHP_CONST_DECLARATION)
                {
                    Feature::ConstantAttributes
                } else {
                    Feature::Attributes
                },
                syntax_range(&node, TK_ATTRIBUTE_OPEN),
            ),
            PHP_NAMED_ARGUMENT => push(
                &mut result,
                Feature::NamedArguments,
                syntax_range(&node, TK_COLON),
            ),
            PHP_MATCH_EXPRESSION => push(
                &mut result,
                Feature::MatchExpressions,
                keyword_range(&node, "match"),
            ),
            PHP_THROW_EXPRESSION => push(
                &mut result,
                Feature::ThrowExpressions,
                keyword_range(&node, "throw"),
            ),
            PHP_ENUM_DECLARATION => push(&mut result, Feature::Enums, keyword_range(&node, "enum")),
            PHP_UNION_TYPE => union_features(&node, &mut result),
            PHP_INTERSECTION_TYPE => {
                if node.ancestor_of_kind(PHP_UNION_TYPE).is_none() {
                    push(
                        &mut result,
                        Feature::IntersectionTypes,
                        node.range_trimmed_trivia(),
                    );
                }
            }
            PHP_CLASS_DECLARATION => {
                if let Some(range) = direct_keyword_range(&node, "readonly") {
                    push(&mut result, Feature::ReadonlyClasses, range);
                }
            }
            PHP_PROPERTY_DECLARATION | PHP_PARAMETER => property_features(&node, &mut result),
            PHP_CLASS_CONST_DECLARATION => constant_features(&node, &mut result),
            PHP_PROPERTY_HOOK_LIST => push(
                &mut result,
                Feature::PropertyHooks,
                syntax_range(&node, TK_OPEN_BRACE),
            ),
            _ => {}
        }
    }
    result.sort_by_key(|occurrence| occurrence.range.start());
    result
}

fn push(result: &mut Vec<Occurrence>, feature: Feature, range: TextRange) {
    if range.end() > range.start() {
        result.push(Occurrence { feature, range });
    }
}

fn syntax_range(node: &SyntaxNode, kind: Kind) -> TextRange {
    node.descendants_with_tokens()
        .find(|element| element.kind() == kind)
        .map_or_else(
            || node.range_trimmed_trivia(),
            |element| element.text_range(),
        )
}

fn keyword_range(node: &SyntaxNode, keyword: &str) -> TextRange {
    node.descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .find(|token| token.kind() == TK_KEYWORD && token.text().eq_ignore_ascii_case(keyword))
        .map_or_else(|| node.range_trimmed_trivia(), |token| token.text_range())
}

fn child_tokens(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> {
    node.children_with_tokens()
        .filter_map(NodeOrToken::into_token)
}

fn direct_keyword_range(node: &SyntaxNode, keyword: &str) -> Option<TextRange> {
    child_tokens(node)
        .find(|token| token.kind() == TK_KEYWORD && token.text().eq_ignore_ascii_case(keyword))
        .map(|token| token.text_range())
}

fn contains_node(node: &SyntaxNode, kind: Kind) -> bool {
    node.descendants()
        .skip(1)
        .any(|descendant| descendant.kind() == kind)
}

fn direct_type(node: &SyntaxNode) -> Option<SyntaxNode> {
    node.children().find(|child| {
        matches!(
            child.kind(),
            PHP_TYPE | PHP_NULLABLE_TYPE | PHP_UNION_TYPE | PHP_INTERSECTION_TYPE
        )
    })
}

fn promoted_parameter(node: &SyntaxNode) -> bool {
    let Some(list) = node
        .parent()
        .filter(|parent| parent.kind() == PHP_PARAMETER_LIST)
    else {
        return false;
    };
    let Some(method) = list
        .parent()
        .filter(|method| method.kind() == PHP_METHOD_DECLARATION)
    else {
        return false;
    };
    if !direct_name_equals(&method, "__construct") {
        return false;
    }
    ["public", "protected", "private", "readonly"]
        .iter()
        .any(|modifier| direct_keyword_range(node, modifier).is_some())
}

fn direct_name_equals(node: &SyntaxNode, name: &str) -> bool {
    node.children()
        .find(|child| child.kind() == PHP_NAME)
        .is_some_and(|child| child.text().to_string().trim().eq_ignore_ascii_case(name))
}

fn modifier_range(node: &SyntaxNode) -> TextRange {
    child_tokens(node)
        .find(|token| {
            token.kind() == TK_KEYWORD
                && matches!(
                    token.text().to_ascii_lowercase().as_str(),
                    "public" | "protected" | "private" | "readonly"
                )
        })
        .map_or_else(|| node.range_trimmed_trivia(), |token| token.text_range())
}

fn asymmetric_visibility_range(node: &SyntaxNode) -> Option<TextRange> {
    let mut state = 0;
    let mut start = None;
    for token in child_tokens(node) {
        if matches!(
            token.kind(),
            TK_WHITESPACE | TK_LINE_BREAK | TK_LINE_COMMENT | TK_BLOCK_COMMENT
        ) {
            continue;
        }
        match state {
            0 => {
                if visibility_keyword(&token) {
                    start = Some(token.text_range().start());
                    state = 1;
                }
            }
            1 => {
                if token.kind() == TK_OPEN_PAREN {
                    state = 2;
                } else if visibility_keyword(&token) {
                    start = Some(token.text_range().start());
                } else {
                    state = 0;
                }
            }
            2 => {
                state = if matches!(token.kind(), TK_IDENTIFIER | TK_KEYWORD)
                    && token.text().eq_ignore_ascii_case("set")
                {
                    3
                } else {
                    0
                };
            }
            _ => {
                if token.kind() == TK_CLOSE_PAREN {
                    return Some(TextRange::new(start?, token.text_range().end()));
                }
                state = 0;
            }
        }
    }
    None
}

fn visibility_keyword(token: &SyntaxToken) -> bool {
    token.kind() == TK_KEYWORD
        && matches!(
            token.text().to_ascii_lowercase().as_str(),
            "public" | "protected" | "private"
        )
}

fn token_features(token: &SyntaxToken, result: &mut Vec<Occurrence>) {
    let feature = match token.kind() {
        TK_NULLSAFE_OBJECT_OPERATOR => Feature::NullsafeOperator,
        TK_OPERATOR if token.text() == "??=" => Feature::CoalesceAssignment,
        TK_OPERATOR if token.text() == "|>" => Feature::PipeOperator,
        TK_COMMA => {
            let next =
                std::iter::successors(token.next_sibling_or_token(), |e| e.next_sibling_or_token())
                    .find(|e| !e.kind().is_trivia());
            if next.is_none_or(|e| e.kind() != TK_CLOSE_PAREN) {
                return;
            }
            match token.parent().map(|p| p.kind()) {
                Some(PHP_ARGUMENT_LIST) => Feature::TrailingCallComma,
                Some(PHP_PARAMETER_LIST) => Feature::TrailingParameterComma,
                _ => return,
            }
        }
        TK_ELLIPSIS | TK_QUESTION => {
            let Some(parent) = token.parent() else { return };
            match parent.kind() {
                PHP_ARRAY_ITEM if token.kind() == TK_ELLIPSIS => Feature::ArrayUnpacking,
                PHP_ARGUMENT if query::is_variadic_placeholder(&parent) => {
                    return callable_features(&parent, result);
                }
                PHP_ARGUMENT_PLACEHOLDER => {
                    if let Some(arg) = parent.parent() {
                        callable_features(&arg, result);
                    }
                    return;
                }
                _ => return,
            }
        }
        TK_STRING
            if token.text().starts_with("<<<")
                && token.text().rsplit_once('\n').is_some_and(|(_, last)| {
                    last.starts_with([' ', '\t']) && !last.trim().is_empty()
                }) =>
        {
            Feature::IndentedHeredoc
        }
        TK_AMPERSAND if is_list_reference(token) => Feature::ListReferences,
        TK_NUMBER => {
            if token.text().contains('_') {
                push(result, Feature::NumericSeparators, token.text_range());
            }
            if !token.text().starts_with("0o") && !token.text().starts_with("0O") {
                return;
            }
            Feature::ExplicitOctal
        }
        _ => return,
    };
    push(result, feature, token.text_range());
}

// Inspect only actual placeholders. Ordinary calls need no extra argument walk.
fn callable_features(arg: &SyntaxNode, result: &mut Vec<Occurrence>) {
    let Some(list) = arg.parent() else { return };
    if list
        .last_child_or_token()
        .is_none_or(|e| e.kind() != TK_CLOSE_PAREN)
        || std::iter::successors(arg.prev_sibling(), SyntaxNode::prev_sibling)
            .any(|prev| query::is_placeholder_argument(&prev))
    {
        return;
    }
    let Some(call) = list.parent() else { return };
    let feature = if !query::is_variadic_placeholder(arg) || list.children().nth(1).is_some() {
        Feature::PartialApplication
    } else if matches!(
        initializer(&call),
        Some(
            PHP_CONST_DECLARATION
                | PHP_CLASS_CONST_DECLARATION
                | PHP_PROPERTY_DECLARATION
                | PHP_PARAMETER
                | PHP_ATTRIBUTE
                | PHP_ENUM_CASE_DECLARATION
        )
    ) {
        Feature::ConstantCallable
    } else if call.kind() == PHP_CLONE_EXPRESSION {
        Feature::CloneCallable
    } else if call.kind() == PHP_FUNCTION_CALL
        && (direct_name_equals(&call, "exit") || direct_name_equals(&call, "die"))
    {
        Feature::ExitCallable
    } else {
        Feature::FirstClassCallables
    };
    push(result, feature, arg.range_trimmed_trivia());
}

fn type_features(node: &SyntaxNode, result: &mut Vec<Occurrence>) {
    let Some(name) = node.first_child().filter(|name| name.kind() == PHP_NAME) else {
        return;
    };
    let mut tokens = child_tokens(&name).filter(|t| !t.kind().is_trivia());
    let Some(token) = tokens.next() else { return };
    if tokens.next().is_some() {
        return;
    }
    let standalone = !node.parent().is_some_and(|p| p.kind() == PHP_UNION_TYPE);
    let text = token.text();
    let feature = if text.eq_ignore_ascii_case("mixed") {
        Feature::MixedType
    } else if text.eq_ignore_ascii_case("never") {
        Feature::NeverType
    } else if text.eq_ignore_ascii_case("static") {
        Feature::StaticReturn
    } else if text.eq_ignore_ascii_case("true") {
        Feature::TrueType
    } else if standalone && text.eq_ignore_ascii_case("false") {
        Feature::StandaloneFalse
    } else if standalone && text.eq_ignore_ascii_case("null") {
        Feature::StandaloneNull
    } else {
        return;
    };
    push(result, feature, token.text_range());
}

/// Arrays, operators and constructor arguments can nest inside an initializer.
/// Executable bodies start a fresh context even when the closure is a default.
fn initializer(node: &SyntaxNode) -> Option<Kind> {
    for ancestor in node.ancestors().skip(1) {
        match ancestor.kind() {
            kind @ (PHP_PARAMETER
            | PHP_CONST_DECLARATION
            | PHP_STATIC_STATEMENT
            | PHP_ATTRIBUTE
            | PHP_CLASS_CONST_DECLARATION
            | PHP_PROPERTY_DECLARATION
            | PHP_ENUM_CASE_DECLARATION) => return Some(kind),
            PHP_CLOSURE
            | PHP_ARROW_FUNCTION
            | PHP_BLOCK
            | PHP_ANONYMOUS_CLASS
            | PHP_PROPERTY_HOOK
            | PHP_EXPRESSION_STATEMENT
            | PHP_RETURN_STATEMENT => break,
            _ => {}
        }
    }
    None
}

fn creation_features(node: &SyntaxNode, result: &mut Vec<Occurrence>) {
    let Some(parent) = node.parent() else { return };
    let feature = match parent.kind() {
        PHP_MEMBER_ACCESS | PHP_MEMBER_CALL | PHP_SCOPED_ACCESS | PHP_SCOPED_CALL
        | PHP_ARRAY_ACCESS | PHP_FUNCTION_CALL
            if parent.first_child().as_ref() == Some(node) =>
        {
            Feature::NewDereference
        }
        _ if matches!(
            initializer(node),
            Some(PHP_PARAMETER | PHP_CONST_DECLARATION | PHP_STATIC_STATEMENT | PHP_ATTRIBUTE)
        ) =>
        {
            Feature::NewInInitializers
        }
        _ => return,
    };
    push(result, feature, keyword_range(node, "new"));
}

fn union_features(node: &SyntaxNode, result: &mut Vec<Occurrence>) {
    // Multi-catch syntax predates PHP 8 union type declarations.
    if node.parent().is_some_and(|p| p.kind() == PHP_CATCH_CLAUSE) {
        return;
    }
    let feature = if contains_node(node, PHP_INTERSECTION_TYPE) {
        Feature::DnfTypes
    } else if node.children().count() == 2
        && node
            .children()
            .all(|ty| direct_name_equals(&ty, "false") || direct_name_equals(&ty, "null"))
    {
        // false|null has the same minimum as ?false.
        Feature::StandaloneFalse
    } else {
        Feature::UnionTypes
    };
    push(result, feature, node.range_trimmed_trivia());
}

fn constant_features(node: &SyntaxNode, result: &mut Vec<Occurrence>) {
    if let Some(range) = direct_keyword_range(node, "final") {
        push(result, Feature::FinalConstants, range);
    }
    if node
        .ancestors()
        .nth(2)
        .is_some_and(|owner| owner.kind() == PHP_TRAIT_DECLARATION)
    {
        push(
            result,
            Feature::TraitConstants,
            keyword_range(node, "const"),
        );
    }
    if let Some(ty) = direct_type(node) {
        push(
            result,
            Feature::TypedClassConstants,
            ty.range_trimmed_trivia(),
        );
    }
}

fn property_features(node: &SyntaxNode, result: &mut Vec<Occurrence>) {
    let promoted = node.kind() == PHP_PARAMETER;
    if promoted && !promoted_parameter(node) {
        return;
    }
    let readonly = direct_keyword_range(node, "readonly");
    if let Some(range) = readonly {
        push(result, Feature::ReadonlyProperties, range);
    }
    if let Some(range) = asymmetric_visibility_range(node) {
        let feature = if direct_keyword_range(node, "static").is_some() {
            Feature::StaticAsymmetricVisibility
        } else {
            Feature::AsymmetricVisibility
        };
        push(result, feature, range);
    }
    if let Some(range) = direct_keyword_range(node, "final") {
        push(
            result,
            if promoted {
                Feature::FinalPromotion
            } else {
                Feature::FinalProperties
            },
            range,
        );
    }
    if promoted {
        push(result, Feature::PropertyPromotion, modifier_range(node));
        return;
    }
    if let Some(ty) = direct_type(node) {
        push(result, Feature::TypedProperties, ty.range_trimmed_trivia());
    }
    if let Some(equals) = child_tokens(node).find(|t| t.kind() == TK_EQUALS)
        && (readonly.is_some()
            || node
                .ancestors()
                .nth(2)
                .is_some_and(|owner| direct_keyword_range(&owner, "readonly").is_some()))
    {
        push(result, Feature::ReadonlyDefaults, equals.text_range());
    }
}

fn is_list_reference(token: &SyntaxToken) -> bool {
    let Some(unary) = token.parent().filter(|n| n.kind() == PHP_UNARY_EXPRESSION) else {
        return false;
    };
    let Some(array) = unary.ancestors().nth(2).filter(|n| n.kind() == PHP_ARRAY) else {
        return false;
    };
    array.parent().is_some_and(|parent| {
        parent.kind() == PHP_ASSIGNMENT_EXPRESSION && parent.first_child() == Some(array)
    })
}

fn static_features(node: &SyntaxNode, result: &mut Vec<Occurrence>) {
    for assignment in node
        .children()
        .filter(|c| c.kind() == PHP_ASSIGNMENT_EXPRESSION)
    {
        let Some(value) = assignment.children().nth(1) else {
            continue;
        };
        if value.descendants().any(|expr| {
            matches!(
                expr.kind(),
                PHP_FUNCTION_CALL
                    | PHP_MEMBER_CALL
                    | PHP_SCOPED_CALL
                    | PHP_VARIABLE
                    | PHP_CLOSURE
                    | PHP_ARROW_FUNCTION
                    | PHP_ASSIGNMENT_EXPRESSION
                    | PHP_MATCH_EXPRESSION
                    | PHP_CLONE_EXPRESSION
                    | PHP_CAST_EXPRESSION
                    | PHP_THROW_EXPRESSION
                    | PHP_YIELD_EXPRESSION
            )
        }) {
            push(
                result,
                Feature::DynamicStaticInitializers,
                value.range_trimmed_trivia(),
            );
        }
    }
}
