//! Strict match comparisons and closed enum sets.
use super::*;
use std::collections::{HashMap, HashSet};
use swlsp_parser_php::syntax::{
    PHP_BOOLEAN, PHP_MATCH_ARM, PHP_MATCH_EXPRESSION, PHP_NAMED_ARGUMENT, PHP_NULL, TK_ARROW,
    TK_BLOCK_COMMENT, TK_CLOSE_BRACE, TK_COMMA, TK_ELLIPSIS, TK_LINE_BREAK, TK_LINE_COMMENT,
    TK_OPEN_BRACE, TK_SCOPE_RESOLUTION, TK_WHITESPACE,
};
use swlsp_php::DocumentTypeExt as _;
use swlsp_php_literal::backing_literal;

pub const ADD_ARMS: &str = "php.add-missing-match-arms";
pub const REMOVE_ARM: &str = "php.remove-duplicate-match-arm";

#[derive(Clone, Hash, PartialEq, Eq)]
enum Value {
    Literal(Kind, String),
    Case(SymbolId, String),
}

// Strict equality can only hold within a single PHP runtime type.
// In particular, neither numeric strings nor floats compare equal to ints.
fn runtime_kind(kind: Kind) -> Option<Kind> {
    Some(match kind {
        Kind::Int | Kind::LiteralInt => Kind::Int,
        Kind::String | Kind::LiteralString | Kind::ClassString => Kind::String,
        Kind::True | Kind::False | Kind::Bool => Kind::Bool,
        Kind::Null => Kind::Null,
        Kind::Float | Kind::LiteralFloat => Kind::Float,
        Kind::Array | Kind::List | Kind::ArrayShape | Kind::NonEmptyArray | Kind::NonEmptyList => {
            Kind::Array
        }
        Kind::Object | Kind::ObjectShape | Kind::SelfType | Kind::Static | Kind::Parent => {
            Kind::Object
        }
        Kind::Resource => Kind::Resource,
        _ => return None,
    })
}

fn known_value(node: &SyntaxNode, cases: &HashMap<TextSize, Value>) -> Option<Value> {
    if let Some(ty) = backing_literal(node) {
        return Some(Value::Literal(ty.kind(), ty.name().to_owned()));
    }
    if matches!(node.kind(), PHP_BOOLEAN | PHP_NULL) {
        return Some(Value::Literal(
            swlsp_php_literal::type_of(node)?.kind(),
            String::new(),
        ));
    }
    if node.kind() == PHP_NAME {
        let name = query::name_value(node);
        let rest = name.strip_prefix('\\')?;
        let kind = if rest.eq_ignore_ascii_case("true") {
            Kind::True
        } else if rest.eq_ignore_ascii_case("false") {
            Kind::False
        } else if rest.eq_ignore_ascii_case("null") {
            Kind::Null
        } else {
            return None;
        };
        return Some(Value::Literal(kind, String::new()));
    }
    if !matches!(node.kind(), PHP_MEMBER_ACCESS | PHP_SCOPED_ACCESS) {
        return None;
    }
    // A dynamic receiver may have side effects even if its type is known.
    let mut children = node.children();
    if children.next()?.kind() != PHP_NAME {
        return None;
    }
    let name = children.next()?;
    cases.get(&name.range_trimmed_trivia().start()).cloned()
}

impl DiagnosticRun<'_> {
    pub(super) fn check_enum_from(&mut self, reference: &Reference, method: &Symbol) {
        let Some(owner) = self.snapshot.symbol_view(&method.container) else {
            return;
        };
        if owner.kind() != SymbolKind::Enum {
            return;
        }
        let Some(callee) = self
            .root
            .node_at(reference.range.start())
            .and_then(|n| n.ancestors().find(|a| a.kind() == PHP_NAME))
        else {
            return;
        };
        let Some(call) = callee.parent().filter(|p| p.kind() == PHP_SCOPED_CALL) else {
            return;
        };
        let Some(sep) = call.child_token_of_kind(TK_SCOPE_RESOLUTION) else {
            return;
        };
        if callee.text_range().start() < sep.text_range().end() {
            return;
        }
        let mut arguments = query::arguments(&call);
        let (Some(arg_node), None) = (arguments.next(), arguments.next()) else {
            return;
        };
        if arg_node.child_token_of_kind(TK_ELLIPSIS).is_some() {
            return;
        }
        let named = arg_node.kind() == PHP_NAMED_ARGUMENT;
        if named
            && !query::direct_child(&arg_node, PHP_NAME)
                .is_some_and(|n| query::name_value(&n) == "value")
        {
            return;
        }
        let Some(arg) = arg_node
            .children()
            .find(|child| !(named && child.kind() == PHP_NAME))
        else {
            return;
        };
        let Some(value) = backing_literal(&arg) else {
            return;
        };
        let mut any = false;
        for case in self
            .snapshot
            .member_views_of(owner.id())
            .into_iter()
            .filter(|m| m.kind() == SymbolKind::EnumCase)
        {
            let Some(backing) = case.enum_backing() else {
                return;
            };
            if backing.kind() != value.kind() || backing == value {
                return;
            }
            any = true;
        }
        let range = arg.range_trimmed_trivia();
        if any && !self.suppressed(range, "php.enumValue") {
            self.diagnostics.push(problem(
                "php.enumValue",
                range,
                DiagnosticSeverity::WARNING,
                format!(
                    "No case of {} has backing value {value}. from() will throw ValueError.",
                    owner.name()
                ),
            ));
        }
    }

    pub(super) fn add_match_problems(&mut self, ctx: &Context) {
        static MATCH: std::sync::LazyLock<swlsp_textutil::FoldAsciiMatcher> =
            std::sync::LazyLock::new(|| swlsp_textutil::FoldAsciiMatcher::new(&["match"]));
        if !MATCH.contains_str(self.document.source()) {
            return;
        }
        let mut matches = self
            .root
            .descendants()
            .filter(|n| n.kind() == PHP_MATCH_EXPRESSION)
            .peekable();
        if matches.peek().is_none() {
            return;
        }
        let mut cases = HashMap::new();
        for reference in &self.semantic.references {
            if ctx.is_cancelled() {
                return;
            }
            if matches!(
                reference.target_kind,
                SymbolKind::ClassConstant | SymbolKind::EnumCase
            ) && let Some(case) = self.snapshot.symbol_view(&reference.resolved)
                && case.kind() == SymbolKind::EnumCase
            {
                cases.insert(
                    reference.range.start(),
                    Value::Case(case.container().into(), case.name().to_owned()),
                );
            }
        }
        for node in matches {
            if ctx.is_cancelled() {
                return;
            }
            self.check_match(&node, &cases);
        }
    }

    fn check_match(&mut self, node: &SyntaxNode, cases: &HashMap<TextSize, Value>) {
        let Some(subject) = node.child_node_of_kind(PHP_PARENTHESIZED) else {
            return;
        };
        let Some(selector) = subject.children().next() else {
            return;
        };
        if node.child_token_of_kind(TK_CLOSE_BRACE).is_none()
            || self
                .document
                .parse_errors()
                .iter()
                .any(|e| e.range.intersect(node.text_range()).is_some())
        {
            return;
        }
        // Narrowing records the matched branch on the inner expression.
        // The parentheses retain the subject type before any arm ran.
        let ty = self.semantic.type_of(&subject).ty;
        let enums = if ty.kind() == Kind::Object && !ty.name().is_empty() {
            self.snapshot.class_views(ty.name())
        } else {
            Vec::new()
        };
        let owner = match enums.as_slice() {
            [one] if one.kind() == SymbolKind::Enum => Some(*one),
            _ => None,
        };
        let mut seen = HashSet::new();
        let subject_value = known_value(&selector, cases);
        let mut exhaustive_check = owner.is_some() && subject_value.is_none();
        for arm in node.children().filter(|n| n.kind() == PHP_MATCH_ARM) {
            let Some(arrow) = arm.child_token_of_kind(TK_ARROW) else {
                return;
            };
            let conditions: Vec<_> = arm
                .children()
                .take_while(|n| n.text_range().end() <= arrow.text_range().start())
                .collect();
            if conditions.is_empty() {
                exhaustive_check = false;
            }
            for condition in &conditions {
                let value = known_value(condition, cases);
                let range = condition.range_trimmed_trivia();
                let condition_kind = match &value {
                    Some(Value::Case(..)) => Kind::Object,
                    Some(Value::Literal(kind, _)) => *kind,
                    None => {
                        exhaustive_check = false;
                        self.semantic.type_of(condition).ty.kind()
                    }
                };
                let impossible = match (&subject_value, &value) {
                    (Some(a), Some(b)) => a != b,
                    (_, Some(Value::Case(id, _))) if owner.is_some() => {
                        owner.is_some_and(|o| o.id() != id.as_str())
                    }
                    _ => runtime_kind(ty.kind())
                        .zip(runtime_kind(condition_kind))
                        .is_some_and(|(a, b)| a != b),
                };
                if value.is_some_and(|v| !seen.insert(v)) {
                    if self.suppressed(range, "php.matchDuplicate") {
                        continue;
                    }
                    let mut p = problem(
                        "php.matchDuplicate",
                        range,
                        DiagnosticSeverity::WARNING,
                        "An earlier match condition already handles this value.".into(),
                    );
                    if conditions.len() == 1
                        && !has_comments_or_yield(&arm)
                        && !has_trailing_comment(&arm)
                    {
                        p.element = Some(arm.clone().into());
                        p.fixes.push(swlsp_lsp::bind_fix(REMOVE_ARM, ()));
                    }
                    self.diagnostics.push(p);
                } else if impossible && !self.suppressed(range, "php.matchImpossible") {
                    self.diagnostics.push(problem(
                        "php.matchImpossible",
                        range,
                        DiagnosticSeverity::WARNING,
                        "This condition cannot equal the match subject under strict comparison."
                            .into(),
                    ));
                }
            }
        }
        let Some(owner) = owner.filter(|_| exhaustive_check) else {
            return;
        };
        let range = selector.range_trimmed_trivia();
        if self.suppressed(range, "php.matchMissing") {
            return;
        }
        let mut missing_cases: Vec<_> = self
            .snapshot
            .member_views_of(owner.id())
            .into_iter()
            .filter(|v| {
                v.kind() == SymbolKind::EnumCase
                    && !seen.contains(&Value::Case(owner.symbol_id(), v.name().to_owned()))
            })
            .collect();
        missing_cases.sort_by(|left, right| {
            left.selection_range()
                .start()
                .cmp(&right.selection_range().start())
                .then_with(|| left.name().cmp(right.name()))
        });
        let missing: Vec<_> = missing_cases
            .into_iter()
            .map(|v| {
                format!(
                    "\\{}::{}",
                    owner.fully_qualified().trim_start_matches('\\'),
                    v.name()
                )
            })
            .collect();
        if missing.is_empty() {
            return;
        }
        let mut p = problem(
            "php.matchMissing",
            range,
            DiagnosticSeverity::WARNING,
            format!("Unhandled enum cases: {}", missing.join(", ")),
        );
        p.payload = Some(json!({"missing":missing}));
        let blocked_by_comment = match node.children().filter(|n| n.kind() == PHP_MATCH_ARM).last()
        {
            Some(arm) => has_trailing_comment(&arm),
            None => has_comment_in_empty_match(node),
        };
        if !blocked_by_comment {
            p.element = Some(node.clone().into());
            p.fixes.push(swlsp_lsp::bind_fix(ADD_ARMS, ()));
        }
        self.diagnostics.push(p);
    }
}

fn has_comments_or_yield(arm: &SyntaxNode) -> bool {
    arm.descendants_with_tokens().any(|e| {
        matches!(
            e.kind(),
            TK_BLOCK_COMMENT | TK_LINE_COMMENT | swlsp_parser_php::syntax::PHP_YIELD_EXPRESSION
        )
    })
}

fn has_comment_in_empty_match(node: &SyntaxNode) -> bool {
    let Some(open) = node.child_token_of_kind(TK_OPEN_BRACE) else {
        return true;
    };
    let mut token = open.next_token();
    while let Some(next) = token {
        match next.kind() {
            TK_WHITESPACE | TK_LINE_BREAK => token = next.next_token(),
            TK_BLOCK_COMMENT | TK_LINE_COMMENT => return true,
            _ => return false,
        }
    }
    false
}

// Comments between the result and its comma belong to the match itself.
// A same-line comment after the comma may be leading trivia on the next arm.
fn has_trailing_comment(arm: &SyntaxNode) -> bool {
    let Some(last) = arm.last_token() else {
        return true;
    };
    let mut token = last.next_token();
    while let Some(next) = token {
        match next.kind() {
            TK_WHITESPACE | TK_COMMA | TK_LINE_BREAK => token = next.next_token(),
            TK_BLOCK_COMMENT | TK_LINE_COMMENT => return true,
            _ => return false,
        }
    }
    false
}
