use swlsp_parser_php::{query, syntax::*};
use swlsp_php_project::Version;
use swlsp_syntax::rowan::NodeOrToken;
use swlsp_syntax::{Kind, SyntaxNode, SyntaxNodeExt, SyntaxToken, TextRange};

use crate::Feature;

/// Ties a registered language feature to the syntax that uses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Occurrence {
    pub feature: Feature,
    pub range: TextRange,
}

#[derive(Clone, Copy)]
struct Filter {
    target: Option<Version>,
    need_7_3: bool,
    need_7_4: bool,
    need_8_0: bool,
    need_8_1: bool,
    need_8_2: bool,
    need_8_3: bool,
    need_8_4: bool,
    need_8_5: bool,
    need_8_6: bool,
}

impl Filter {
    fn all() -> Self {
        Self {
            target: None,
            need_7_3: true,
            need_7_4: true,
            need_8_0: true,
            need_8_1: true,
            need_8_2: true,
            need_8_3: true,
            need_8_4: true,
            need_8_5: true,
            need_8_6: true,
        }
    }

    fn unsupported_for(target: Version) -> Self {
        let need = |major, minor| !target.at_least(major, minor);
        Self {
            target: Some(target),
            need_7_3: need(7, 3),
            need_7_4: need(7, 4),
            need_8_0: need(8, 0),
            need_8_1: need(8, 1),
            need_8_2: need(8, 2),
            need_8_3: need(8, 3),
            need_8_4: need(8, 4),
            need_8_5: need(8, 5),
            need_8_6: need(8, 6),
        }
    }

    #[inline]
    fn accepts(self, feature: Feature) -> bool {
        self.target
            .is_none_or(|target| !crate::supports(target, feature))
    }
}

/// Every version-gated syntax occurrence in source order. No version
/// filtering happens here so diagnostics, completion, code actions, and tests
/// share one classification.
pub fn detect(root: &SyntaxNode) -> Vec<Occurrence> {
    detect_filtered(root, Filter::all())
}

/// Version-gated syntax occurrences unsupported by `target`, in source order.
/// Skips checks for features already supported by `target`.
pub fn detect_unsupported(root: &SyntaxNode, target: Version) -> Vec<Occurrence> {
    let max = crate::max_feature_version();
    if target.at_least(max.major, max.minor) {
        return Vec::new();
    }
    detect_filtered(root, Filter::unsupported_for(target))
}

fn detect_filtered(root: &SyntaxNode, filter: Filter) -> Vec<Occurrence> {
    let mut result = Vec::new();
    for element in root.descendants_with_tokens() {
        let node = match element {
            NodeOrToken::Token(token) => {
                token_features(&token, filter, &mut result);
                continue;
            }
            NodeOrToken::Node(node) => node,
        };
        match node.kind() {
            PHP_ANONYMOUS_CLASS if filter.need_8_3 => {
                if let Some(range) = direct_keyword_range(&node, "readonly") {
                    push(&mut result, filter, Feature::ReadonlyAnonymous, range);
                }
            }
            PHP_CAST_EXPRESSION if filter.need_8_5 => {
                if let Some(token) =
                    child_tokens(&node).find(|token| token.text().eq_ignore_ascii_case("void"))
                {
                    push(&mut result, filter, Feature::VoidCast, token.text_range());
                }
            }
            PHP_STATIC_STATEMENT if filter.need_8_3 => static_features(&node, filter, &mut result),
            PHP_ARROW_FUNCTION if filter.need_7_4 => push(
                &mut result,
                filter,
                Feature::ArrowFunctions,
                keyword_range(&node, "fn"),
            ),
            PHP_CLONE_EXPRESSION if filter.need_8_5 => {
                if let Some(second) = node
                    .child_node_of_kind(PHP_ARGUMENT_LIST)
                    .and_then(|list| list.children().nth(1))
                {
                    push(
                        &mut result,
                        filter,
                        Feature::CloneWith,
                        second.range_trimmed_trivia(),
                    );
                }
            }
            PHP_TYPE if filter.need_8_2 => type_features(&node, filter, &mut result),
            PHP_CATCH_CLAUSE
                if filter.need_8_0
                    && !node.children().any(|c| c.kind() == PHP_VARIABLE)
                    && child_tokens(&node).any(|t| t.kind() == TK_CLOSE_PAREN) =>
            {
                push(
                    &mut result,
                    filter,
                    Feature::NonCapturingCatch,
                    keyword_range(&node, "catch"),
                )
            }
            PHP_ASSIGNMENT_EXPRESSION if filter.need_8_6 => {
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
                        filter,
                        Feature::ConstantObjectWrite,
                        target.range_trimmed_trivia(),
                    );
                }
            }
            PHP_OBJECT_CREATION if filter.need_8_4 => creation_features(&node, filter, &mut result),
            PHP_MEMBER_ACCESS | PHP_SCOPED_ACCESS
                if filter.need_8_3
                    && child_tokens(&node).any(|t| t.kind() == TK_SCOPE_RESOLUTION) =>
            {
                if let Some(brace) = child_tokens(&node).find(|t| t.kind() == TK_OPEN_BRACE) {
                    push(
                        &mut result,
                        filter,
                        Feature::DynamicConstants,
                        brace.text_range(),
                    );
                }
            }
            PHP_ATTRIBUTE_GROUP if filter.need_8_5 => {
                let is_global_const = node
                    .parent()
                    .is_some_and(|p| p.kind() == PHP_CONST_DECLARATION);
                let feature = if is_global_const {
                    Feature::ConstantAttributes
                } else {
                    if !filter.need_8_0 {
                        continue;
                    }
                    Feature::Attributes
                };
                push(
                    &mut result,
                    filter,
                    feature,
                    syntax_range(&node, TK_ATTRIBUTE_OPEN),
                );
            }
            PHP_NAMED_ARGUMENT if filter.need_8_0 => push(
                &mut result,
                filter,
                Feature::NamedArguments,
                syntax_range(&node, TK_COLON),
            ),
            PHP_MATCH_EXPRESSION if filter.need_8_0 => push(
                &mut result,
                filter,
                Feature::MatchExpressions,
                keyword_range(&node, "match"),
            ),
            PHP_THROW_EXPRESSION if filter.need_8_0 => push(
                &mut result,
                filter,
                Feature::ThrowExpressions,
                keyword_range(&node, "throw"),
            ),
            PHP_ENUM_DECLARATION if filter.need_8_1 => push(
                &mut result,
                filter,
                Feature::Enums,
                keyword_range(&node, "enum"),
            ),
            PHP_UNION_TYPE if filter.need_8_2 => union_features(&node, filter, &mut result),
            PHP_INTERSECTION_TYPE if filter.need_8_1 => {
                if !node
                    .parent()
                    .is_some_and(|parent| parent.kind() == PHP_INTERSECTION_TYPE)
                    && node.ancestor_of_kind(PHP_UNION_TYPE).is_none()
                {
                    push(
                        &mut result,
                        filter,
                        Feature::IntersectionTypes,
                        node.range_trimmed_trivia(),
                    );
                }
            }
            PHP_CLASS_DECLARATION if filter.need_8_2 => {
                if let Some(range) = direct_keyword_range(&node, "readonly") {
                    push(&mut result, filter, Feature::ReadonlyClasses, range);
                }
            }
            PHP_PROPERTY_DECLARATION | PHP_PARAMETER if filter.need_8_6 => {
                property_features(&node, filter, &mut result);
            }
            PHP_CLASS_CONST_DECLARATION if filter.need_8_3 => {
                constant_features(&node, filter, &mut result);
            }
            PHP_PROPERTY_HOOK_LIST if filter.need_8_4 => push(
                &mut result,
                filter,
                Feature::PropertyHooks,
                syntax_range(&node, TK_OPEN_BRACE),
            ),
            _ => {}
        }
    }
    if result.len() > 1 {
        result.sort_by_key(|occurrence| occurrence.range.start());
    }
    result
}

#[inline]
fn push(result: &mut Vec<Occurrence>, filter: Filter, feature: Feature, range: TextRange) {
    if filter.accepts(feature) && range.end() > range.start() {
        result.push(Occurrence { feature, range });
    }
}

fn syntax_range(node: &SyntaxNode, kind: Kind) -> TextRange {
    child_tokens(node)
        .find(|token| token.kind() == kind)
        .map_or_else(|| node.range_trimmed_trivia(), |token| token.text_range())
}

fn keyword_range(node: &SyntaxNode, keyword: &str) -> TextRange {
    direct_keyword_range(node, keyword).unwrap_or_else(|| node.range_trimmed_trivia())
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

fn is_constructor_parameter(node: &SyntaxNode) -> bool {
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
    direct_name_equals(&method, "__construct")
}

fn direct_name_equals(node: &SyntaxNode, name: &str) -> bool {
    let Some(name_node) = node.children().find(|child| child.kind() == PHP_NAME) else {
        return false;
    };
    let mut tokens = child_tokens(&name_node).filter(|token| !token.kind().is_trivia());
    tokens
        .next()
        .is_some_and(|token| token.text().eq_ignore_ascii_case(name))
        && tokens.next().is_none()
}

fn visibility_keyword(token: &SyntaxToken) -> bool {
    token.kind() == TK_KEYWORD
        && (token.text().eq_ignore_ascii_case("public")
            || token.text().eq_ignore_ascii_case("protected")
            || token.text().eq_ignore_ascii_case("private"))
}

fn token_features(token: &SyntaxToken, filter: Filter, result: &mut Vec<Occurrence>) {
    let feature = match token.kind() {
        TK_NULLSAFE_OBJECT_OPERATOR if filter.need_8_0 => Feature::NullsafeOperator,
        TK_OPERATOR if filter.need_7_4 && token.text() == "??=" => Feature::CoalesceAssignment,
        TK_OPERATOR if filter.need_8_5 && token.text() == "|>" => Feature::PipeOperator,
        TK_COMMA if filter.need_8_0 => {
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
        TK_ELLIPSIS | TK_QUESTION if filter.need_8_6 => {
            let Some(parent) = token.parent() else { return };
            match parent.kind() {
                PHP_ARRAY_ITEM if filter.need_7_4 && token.kind() == TK_ELLIPSIS => {
                    Feature::ArrayUnpacking
                }
                PHP_ARGUMENT if query::is_variadic_placeholder(&parent) => {
                    return callable_features(&parent, filter, result);
                }
                PHP_ARGUMENT_PLACEHOLDER => {
                    if let Some(arg) = parent.parent() {
                        callable_features(&arg, filter, result);
                    }
                    return;
                }
                _ => return,
            }
        }
        TK_STRING
            if filter.need_7_3
                && token.text().starts_with("<<<")
                && token.text().rsplit_once('\n').is_some_and(|(_, last)| {
                    last.starts_with([' ', '\t']) && !last.trim().is_empty()
                }) =>
        {
            Feature::IndentedHeredoc
        }
        TK_AMPERSAND if filter.need_7_3 && is_list_reference(token) => Feature::ListReferences,
        TK_NUMBER if filter.need_8_1 => {
            if filter.need_7_4 && token.text().contains('_') {
                push(
                    result,
                    filter,
                    Feature::NumericSeparators,
                    token.text_range(),
                );
            }
            if !token.text().starts_with("0o") && !token.text().starts_with("0O") {
                return;
            }
            Feature::ExplicitOctal
        }
        _ => return,
    };
    push(result, filter, feature, token.text_range());
}

// Inspect only actual placeholders. Ordinary calls need no extra argument walk.
fn callable_features(arg: &SyntaxNode, filter: Filter, result: &mut Vec<Occurrence>) {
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
    push(result, filter, feature, arg.range_trimmed_trivia());
}

fn type_features(node: &SyntaxNode, filter: Filter, result: &mut Vec<Occurrence>) {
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
    push(result, filter, feature, token.text_range());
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

fn is_dereference_parent(parent: &SyntaxNode, child: &SyntaxNode) -> bool {
    matches!(
        parent.kind(),
        PHP_MEMBER_ACCESS
            | PHP_MEMBER_CALL
            | PHP_SCOPED_ACCESS
            | PHP_SCOPED_CALL
            | PHP_ARRAY_ACCESS
            | PHP_FUNCTION_CALL
    ) && parent.first_child().as_ref() == Some(child)
}

fn is_new_dereference(node: &SyntaxNode, parent: &SyntaxNode) -> bool {
    let mut has_name = false;
    let mut has_args = false;
    let mut has_anonymous = false;
    for child in node.children() {
        match child.kind() {
            PHP_NAME => has_name = true,
            PHP_ARGUMENT_LIST => has_args = true,
            PHP_ANONYMOUS_CLASS => has_anonymous = true,
            _ => {}
        }
    }
    // `new Foo()->bar()` or `new class {}->bar()`. Dynamic instantiations such
    // as `new $this->className()` have a `PHP_NAME` without an argument list
    // inside `PHP_OBJECT_CREATION`.
    if (has_anonymous || (has_name && has_args)) && is_dereference_parent(parent, node) {
        return true;
    }
    // `new ($expr)()->bar()`: the parser wraps `new ($expr)` in a
    // `PHP_FUNCTION_CALL` for the constructor `()`, so a dereference sits one
    // level higher.
    !has_name
        && !has_anonymous
        && has_args
        && parent.kind() == PHP_FUNCTION_CALL
        && parent.first_child().as_ref() == Some(node)
        && parent
            .parent()
            .is_some_and(|grandparent| is_dereference_parent(&grandparent, parent))
}

fn creation_features(node: &SyntaxNode, filter: Filter, result: &mut Vec<Occurrence>) {
    let Some(parent) = node.parent() else { return };
    let feature = if is_new_dereference(node, &parent) {
        Feature::NewDereference
    } else if filter.need_8_1
        && matches!(
            initializer(node),
            Some(PHP_PARAMETER | PHP_CONST_DECLARATION | PHP_STATIC_STATEMENT | PHP_ATTRIBUTE)
        )
    {
        Feature::NewInInitializers
    } else {
        return;
    };
    push(result, filter, feature, keyword_range(node, "new"));
}

fn union_features(node: &SyntaxNode, filter: Filter, result: &mut Vec<Occurrence>) {
    // Nested union nodes come from left-associative parsing of `A|B|C`; handle
    // the full union once at its outermost node, and skip multi-catch clauses.
    if let Some(parent) = node.parent()
        && matches!(parent.kind(), PHP_UNION_TYPE | PHP_CATCH_CLAUSE)
    {
        return;
    }
    let feature = if contains_node(node, PHP_INTERSECTION_TYPE) {
        Feature::DnfTypes
    } else if is_standalone_false_union(node) {
        // false|null has the same minimum as ?false.
        Feature::StandaloneFalse
    } else {
        Feature::UnionTypes
    };
    push(result, filter, feature, node.range_trimmed_trivia());
}

fn is_standalone_false_union(node: &SyntaxNode) -> bool {
    let mut count = 0;
    let mut has_false = false;
    let mut has_null = false;
    for child in node.children() {
        if child.kind() != PHP_TYPE {
            return false;
        }
        if direct_name_equals(&child, "false") {
            has_false = true;
        } else if direct_name_equals(&child, "null") {
            has_null = true;
        } else {
            return false;
        }
        count += 1;
    }
    count == 2 && has_false && has_null
}

fn constant_features(node: &SyntaxNode, filter: Filter, result: &mut Vec<Occurrence>) {
    if filter.need_8_1
        && let Some(range) = direct_keyword_range(node, "final")
    {
        push(result, filter, Feature::FinalConstants, range);
    }
    if filter.need_8_2
        && node
            .ancestors()
            .nth(2)
            .is_some_and(|owner| owner.kind() == PHP_TRAIT_DECLARATION)
    {
        push(
            result,
            filter,
            Feature::TraitConstants,
            keyword_range(node, "const"),
        );
    }
    if let Some(ty) = direct_type(node) {
        push(
            result,
            filter,
            Feature::TypedClassConstants,
            ty.range_trimmed_trivia(),
        );
    }
}

fn property_features(node: &SyntaxNode, filter: Filter, result: &mut Vec<Occurrence>) {
    let promoted = node.kind() == PHP_PARAMETER;
    if promoted && !filter.need_8_5 {
        return;
    }
    let mut first_promotion = None;
    let mut readonly = None;
    let mut is_static = false;
    let mut final_kw = None;
    let mut asymmetric = None;
    let mut equals = None;
    let mut asym_state = 0u8;
    let mut asym_start = None;

    for token in child_tokens(node) {
        if token.kind().is_trivia() {
            continue;
        }
        if token.kind() == TK_EQUALS && equals.is_none() {
            equals = Some(token.text_range());
        }
        if token.kind() == TK_KEYWORD {
            let text = token.text();
            if visibility_keyword(&token) {
                if first_promotion.is_none() {
                    first_promotion = Some(token.text_range());
                }
            } else if text.eq_ignore_ascii_case("readonly") {
                if first_promotion.is_none() {
                    first_promotion = Some(token.text_range());
                }
                if readonly.is_none() {
                    readonly = Some(token.text_range());
                }
            } else if text.eq_ignore_ascii_case("static") {
                is_static = true;
            } else if text.eq_ignore_ascii_case("final") && final_kw.is_none() {
                final_kw = Some(token.text_range());
            }
        }
        if asymmetric.is_none() {
            match asym_state {
                0 => {
                    if visibility_keyword(&token) {
                        asym_start = Some(token.text_range().start());
                        asym_state = 1;
                    }
                }
                1 => {
                    if token.kind() == TK_OPEN_PAREN {
                        asym_state = 2;
                    } else if visibility_keyword(&token) {
                        asym_start = Some(token.text_range().start());
                    } else {
                        asym_state = 0;
                    }
                }
                2 => {
                    asym_state = if matches!(token.kind(), TK_IDENTIFIER | TK_KEYWORD)
                        && token.text().eq_ignore_ascii_case("set")
                    {
                        3
                    } else {
                        0
                    };
                }
                _ => {
                    if token.kind() == TK_CLOSE_PAREN
                        && let Some(start) = asym_start
                    {
                        asymmetric = Some(TextRange::new(start, token.text_range().end()));
                    }
                    asym_state = 0;
                }
            }
        }
    }

    if promoted && (first_promotion.is_none() || !is_constructor_parameter(node)) {
        return;
    }
    if let Some(range) = readonly {
        push(result, filter, Feature::ReadonlyProperties, range);
    }
    if let Some(range) = asymmetric {
        let feature = if is_static {
            Feature::StaticAsymmetricVisibility
        } else {
            Feature::AsymmetricVisibility
        };
        push(result, filter, feature, range);
    }
    if let Some(range) = final_kw {
        push(
            result,
            filter,
            if promoted {
                Feature::FinalPromotion
            } else {
                Feature::FinalProperties
            },
            range,
        );
    }
    if promoted {
        if let Some(range) = first_promotion {
            push(result, filter, Feature::PropertyPromotion, range);
        }
        return;
    }
    if filter.need_7_4
        && let Some(ty) = direct_type(node)
    {
        push(
            result,
            filter,
            Feature::TypedProperties,
            ty.range_trimmed_trivia(),
        );
    }
    if let Some(equals) = equals
        && (readonly.is_some()
            || node
                .ancestors()
                .nth(2)
                .is_some_and(|owner| direct_keyword_range(&owner, "readonly").is_some()))
    {
        push(result, filter, Feature::ReadonlyDefaults, equals);
    }
}

fn is_list_reference(token: &SyntaxToken) -> bool {
    let Some(parent) = token.parent() else {
        return false;
    };
    let mut current = match parent.kind() {
        // `[$a, &$b] = $values`
        PHP_UNARY_EXPRESSION => {
            let Some(array) = parent
                .ancestors()
                .nth(2)
                .filter(|node| node.kind() == PHP_ARRAY)
            else {
                return false;
            };
            array
        }
        // `list($a, &$b) = $values`
        PHP_ARGUMENT => {
            let Some(call) = parent.ancestors().nth(2).filter(|node| {
                node.kind() == PHP_FUNCTION_CALL && direct_name_equals(node, "list")
            }) else {
                return false;
            };
            call
        }
        _ => return false,
    };
    loop {
        let Some(outer) = current.parent() else {
            return false;
        };
        match outer.kind() {
            PHP_ASSIGNMENT_EXPRESSION => return outer.first_child() == Some(current),
            PHP_ARRAY_ITEM => {
                let Some(array) = outer.parent().filter(|node| node.kind() == PHP_ARRAY) else {
                    return false;
                };
                current = array;
            }
            PHP_ARGUMENT => {
                let Some(call) = outer.ancestors().nth(2).filter(|node| {
                    node.kind() == PHP_FUNCTION_CALL && direct_name_equals(node, "list")
                }) else {
                    return false;
                };
                current = call;
            }
            _ => return false,
        }
    }
}

fn static_features(node: &SyntaxNode, filter: Filter, result: &mut Vec<Occurrence>) {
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
                filter,
                Feature::DynamicStaticInitializers,
                value.range_trimmed_trivia(),
            );
        }
    }
}
