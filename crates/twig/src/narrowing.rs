//! What the conditions around an expression say about it: inside
//! `{% if product.manufacturer %}` the manufacturer is not null.
//!
//! Facts are kept per expression path (`product.manufacturer`); a truthy or
//! non-null path makes every prefix of it non-null as well, because Twig
//! yields null for an attribute of null.

use std::collections::BTreeSet;
use swlsp_php_types::Type;

use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax::*;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt as _, SyntaxToken};

use crate::inference::{SetIndex, arrow_parameter_names, scoped_hash_binding};
use crate::macros::direct_child;
use crate::php_access::{direct_twig_children, first_twig_child};
use crate::template_variable::is_descendant_node;
use crate::{LoopBinding, PhpAccessResolver};

/// The path of a name, an attribute chain or a call with literal arguments
/// on one: `product`, `product.manufacturer`, `product.getCover()`,
/// `measurements.type('weight')`.
pub(crate) fn expression_path(node: &SyntaxNode) -> Option<String> {
    match node.kind() {
        TWIG_EXPRESSION | TWIG_OPERAND | TWIG_PARENTHESES_EXPRESSION => {
            let inner = node
                .children()
                .find(|child| !matches!(child.kind(), TWIG_ARGUMENTS))?;
            expression_path(&inner)
        }
        TWIG_LITERAL_NAME => {
            let text = node.text_string();
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_owned())
        }
        TWIG_ACCESSOR => {
            let operands = direct_twig_children(node, TWIG_OPERAND);
            let receiver = expression_path(operands.first()?)?;
            let member = first_twig_child(operands.get(1)?)
                .filter(|member| member.kind() == TWIG_LITERAL_NAME)?;
            Some(format!("{receiver}.{}", member.text_string().trim()))
        }
        TWIG_FUNCTION_CALL => {
            let arguments = direct_child(node, TWIG_ARGUMENTS)?;
            // The same call with the same literal arguments is taken to
            // return the same value: `measurements.type('weight')`.
            let mut literals = Vec::new();
            for argument in twigquery::list_items(&arguments) {
                let value = unwrap(&argument);
                if argument.kind() != TWIG_EXPRESSION
                    || !matches!(
                        value.kind(),
                        TWIG_LITERAL_STRING
                            | TWIG_LITERAL_NUMBER
                            | TWIG_LITERAL_BOOLEAN
                            | TWIG_LITERAL_NULL
                    )
                    || (value.kind() == TWIG_LITERAL_STRING && !twigquery::string_is_static(&value))
                {
                    return None;
                }
                literals.push(value.text_string().trim().replace('.', "\u{b7}"));
            }
            let callee = direct_child(node, TWIG_OPERAND)?;
            Some(format!(
                "{}({})",
                expression_path(&callee)?,
                literals.join(",")
            ))
        }
        _ => None,
    }
}

/// Facts for one expression path. Keep the two outcomes separate so negation,
/// disjunctions and earlier branches also work for negative type tests.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Fact {
    NonNull,
    Defined,
    InstanceOf(String, bool),
    Element(String, bool),
}

type Conditions = BTreeSet<Fact>;

#[derive(Default)]
struct Facts {
    when_true: Conditions,
    when_false: Conditions,
}

impl Facts {
    fn swapped(self) -> Facts {
        Facts {
            when_true: self.when_false,
            when_false: self.when_true,
        }
    }

    fn positive(fact: Fact) -> Facts {
        Facts {
            when_true: [fact].into(),
            ..Self::default()
        }
    }
}

struct Guard<'a> {
    read: &'a SyntaxNode,
    path: &'a str,
    sets: &'a SetIndex,
    snapshot: &'a swlsp_php_semantic::Snapshot,
}

/// A guard on an outer variable must not describe a loop target, scoped
/// parameter, or newer assignment with the same spelling.
fn scope(node: &SyntaxNode, name: &str) -> Option<SyntaxNode> {
    node.ancestors().skip(1).find(|scope| {
        scope.kind() == TWIG_MACRO
            || scoped_hash_binding(scope, node, name).is_some()
            || (scope.kind() == TWIG_ARROW_FUNCTION
                && arrow_parameter_names(scope)
                    .iter()
                    .any(|parameter| parameter == name))
    })
}

impl Guard<'_> {
    fn same_binding(&self, subject: &SyntaxNode) -> bool {
        let name = self.path.split(['.', '(']).next().unwrap_or_default();
        if let Some(bindings) = self.sets.get(name)
            && bindings.iter().any(|binding| {
                binding.set.text_range().end() > subject.text_range().start()
                    && crate::inference::reach(&binding.set, self.read)
                        != crate::inference::Reach::Never
            })
        {
            return false;
        }
        let target = |node| LoopBinding::enclosing(node, name).map(|binding| binding.declaration);
        target(self.read) == target(subject) && scope(self.read, name) == scope(subject, name)
    }

    /// A true test on a path also rules out null for its prefixes.
    fn truthy(&self, subject: &SyntaxNode) -> Facts {
        if expression_path(subject).is_some_and(|path| {
            path.strip_prefix(self.path)
                .is_some_and(|tail| tail.is_empty() || tail.starts_with('.'))
        }) && self.same_binding(subject)
        {
            Facts::positive(Fact::NonNull)
        } else {
            Facts::default()
        }
    }

    fn equality(&self, left: &SyntaxNode, right: &SyntaxNode) -> Facts {
        let (subject, value) = match (unwrap(left), unwrap(right)) {
            (a, b) if b.kind() == TWIG_LITERAL_NULL => return self.truthy(&a).swapped(),
            (a, b) if a.kind() == TWIG_LITERAL_NULL => return self.truthy(&b).swapped(),
            (a, b) if b.kind() == TWIG_LITERAL_STRING => (a, b),
            (a, b) if a.kind() == TWIG_LITERAL_STRING => (b, a),
            _ => return Facts::default(),
        };
        if !twigquery::string_is_static(&value)
            || !expression_path(&subject)
                .is_some_and(|path| path.strip_suffix(".type") == Some(self.path))
            || !self.same_binding(&subject)
        {
            return Facts::default();
        }
        let Some(kind) = twigquery::string_value(&value).filter(|kind| !kind.is_empty()) else {
            return Facts::default();
        };
        Facts {
            when_true: [Fact::NonNull, Fact::Element(kind.clone(), true)].into(),
            when_false: [Fact::Element(kind, false)].into(),
        }
    }

    fn instance_of(&self, subject: &SyntaxNode, call: &SyntaxNode) -> Facts {
        let Some(literal) = twigquery::string_argument(call, 0) else {
            return Facts::default();
        };
        if !twigquery::string_is_static(&literal) || twigquery::function_argument(call, 1).is_some()
        {
            return Facts::default();
        }
        let Some(class) = twigquery::string_value(&literal) else {
            return Facts::default();
        };
        let mut facts = self.truthy(subject);
        if facts.when_true.is_empty() {
            return facts;
        }
        let name = crate::enum_reference::unescape_twig_class_name(&class);
        let classes = self.snapshot.classes(name.trim_start_matches('\\'));
        let [class] = classes.as_slice() else {
            return Facts::default();
        };
        if expression_path(subject).as_deref() == Some(self.path) {
            let class = class.fully_qualified.to_string();
            facts
                .when_true
                .insert(Fact::InstanceOf(class.clone(), true));
            facts.when_false.insert(Fact::InstanceOf(class, false));
        }
        facts
    }
}

fn operator(binary: &SyntaxNode) -> Option<SyntaxToken> {
    binary
        .children_with_tokens()
        .filter_map(|element| element.into_token())
        .find(|token| !matches!(token.kind(), TK_WHITESPACE | TK_LINE_BREAK))
}

/// The two sides of a binary expression. A nested binary expression is a
/// direct child, anything else is wrapped in an expression node.
pub(crate) fn binary_operands(binary: &SyntaxNode) -> Vec<SyntaxNode> {
    binary.children().collect()
}

pub(crate) fn unwrap(node: &SyntaxNode) -> SyntaxNode {
    let mut current = node.clone();
    while matches!(
        current.kind(),
        TWIG_EXPRESSION | TWIG_OPERAND | TWIG_PARENTHESES_EXPRESSION
    ) {
        match current.children().next() {
            Some(inner) => current = inner,
            None => break,
        }
    }
    current
}

/// The name of a test on the right of `is`: `null`, `defined`, `same as`.
fn test_name(node: &SyntaxNode) -> String {
    let node = unwrap(node);
    match node.kind() {
        TWIG_LITERAL_NULL => "null".to_owned(),
        TWIG_FUNCTION_CALL => direct_child(&node, TWIG_OPERAND)
            .map(|name| name.text_string().trim().to_owned())
            .unwrap_or_default(),
        _ => node.text_string().trim().to_owned(),
    }
}

/// How many assignments a condition is followed through: `{% set guarded =
/// a.b is not null %}` and then `{% if guarded %}`.
const MAX_GUARD_DEPTH: u32 = 4;

fn facts_at(condition: &SyntaxNode, depth: u32, guard: &Guard<'_>) -> Facts {
    let node = unwrap(condition);
    if node.kind() == TWIG_LITERAL_NAME
        && depth < MAX_GUARD_DEPTH
        && let Some(value) = crate::locals::unique_assignment(guard.sets, &node)
    {
        // The variable itself is truthy, and so is what it was set from.
        let own = facts_at(&node, MAX_GUARD_DEPTH, guard);
        let held = facts_at(&value, depth + 1, guard);
        return Facts {
            when_true: own.when_true.union(&held.when_true).cloned().collect(),
            when_false: own.when_false.union(&held.when_false).cloned().collect(),
        };
    }
    let facts = |node: &SyntaxNode| facts_at(node, depth, guard);
    let truthy = |subject: &SyntaxNode| guard.truthy(subject);
    match node.kind() {
        TWIG_UNARY_EXPRESSION => {
            let negation = node
                .children_with_tokens()
                .filter_map(|element| element.into_token())
                .any(|token| token.kind() == TK_NOT);
            match direct_child(&node, TWIG_EXPRESSION) {
                Some(operand) if negation => facts(&operand).swapped(),
                _ => Facts::default(),
            }
        }
        TWIG_BINARY_EXPRESSION => {
            let operands = binary_operands(&node);
            let (Some(operator), [left, right]) = (operator(&node), operands.as_slice()) else {
                return Facts::default();
            };
            match operator.text() {
                "and" | "&&" => {
                    let (left, right) = (facts(left), facts(right));
                    Facts {
                        when_true: left.when_true.union(&right.when_true).cloned().collect(),
                        when_false: left
                            .when_false
                            .intersection(&right.when_false)
                            .cloned()
                            .collect(),
                    }
                }
                "or" | "||" => {
                    let (left, right) = (facts(left), facts(right));
                    Facts {
                        when_true: left
                            .when_true
                            .intersection(&right.when_true)
                            .cloned()
                            .collect(),
                        when_false: left.when_false.union(&right.when_false).cloned().collect(),
                    }
                }
                "is" | "is not" => {
                    let result = match test_name(right).as_str() {
                        // Null when the test holds.
                        "null" | "none" | "empty" => truthy(left).swapped(),
                        "same as" => match direct_child(&unwrap(right), TWIG_ARGUMENTS)
                            .and_then(|arguments| direct_child(&arguments, TWIG_EXPRESSION))
                        {
                            Some(argument) => guard.equality(left, &argument),
                            None => return Facts::default(),
                        },
                        "instanceof" => guard.instance_of(left, &unwrap(right)),
                        "defined" => {
                            let mut facts = truthy(left);
                            if !facts.when_true.is_empty() {
                                // A defined variable can still hold null.
                                if unwrap(left).kind() == TWIG_LITERAL_NAME {
                                    facts.when_true.remove(&Fact::NonNull);
                                }
                                facts.when_true.insert(Fact::Defined);
                            }
                            facts
                        }
                        "iterable" => truthy(left),
                        _ => return Facts::default(),
                    };
                    if operator.text() == "is not" {
                        result.swapped()
                    } else {
                        result
                    }
                }
                "==" | "!=" | "===" | "!==" => {
                    let result = guard.equality(left, right);
                    if operator.text().starts_with('!') {
                        result.swapped()
                    } else {
                        result
                    }
                }
                // A comparison with a number holds for no null value worth
                // guarding: `items|length > 0`, `product.stock > 0`.
                ">" | ">=" => truthy(left),
                _ => Facts::default(),
            }
        }
        TWIG_FILTER if twigquery::filter_name(&node).as_deref() == Some("length") => {
            match direct_child(&node, TWIG_OPERAND) {
                Some(input) => truthy(&input),
                None => Facts::default(),
            }
        }
        _ => truthy(&node),
    }
}

/// What holds where `node` is evaluated, by the conditions
/// around it: `if`/`elseif`/`else` branches, ternaries, and the left side
/// of `and` and `or`.
fn conditions(guard: &Guard<'_>) -> Conditions {
    let node = guard.read;
    let facts = |node: &SyntaxNode| facts_at(node, 0, guard);
    let mut result = Conditions::new();
    let mut inner = node.clone();
    for ancestor in node.ancestors().skip(1) {
        match ancestor.kind() {
            TWIG_MACRO => break,
            TWIG_IF if matches!(inner.kind(), BODY | TWIG_ELSE_IF_BLOCK) => {
                branch_facts(&ancestor, &inner, &mut result, facts)
            }
            TWIG_CONDITIONAL_EXPRESSION => {
                let parts = direct_twig_children(&ancestor, TWIG_EXPRESSION);
                // `a ?: c` has no part between `?` and `:`.
                let elvis = ancestor
                    .children_with_tokens()
                    .filter_map(|element| element.into_token())
                    .skip_while(|token| token.kind() != TK_QUESTION_MARK)
                    .nth(1)
                    .is_some_and(|token| token.kind() == TK_COLON);
                if let Some(position) = parts.iter().position(|part| *part == inner)
                    && position > 0
                {
                    let condition = facts(&parts[0]);
                    if position == 1 && !elvis {
                        result.extend(condition.when_true);
                    } else {
                        result.extend(condition.when_false);
                    }
                }
            }
            TWIG_BINARY_EXPRESSION => {
                let operands = binary_operands(&ancestor);
                if let (Some(operator), [left, right]) = (operator(&ancestor), operands.as_slice())
                    && *right == inner
                {
                    match operator.text() {
                        "and" | "&&" => result.extend(facts(left).when_true),
                        "or" | "||" => result.extend(facts(left).when_false),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        inner = ancestor;
    }
    result
}

/// The facts of the branch `body` of `if_node`: its own condition holds and
/// every earlier one does not.
fn branch_facts(
    if_node: &SyntaxNode,
    body: &SyntaxNode,
    result: &mut Conditions,
    facts: impl Fn(&SyntaxNode) -> Facts,
) {
    let mut earlier: Vec<SyntaxNode> = Vec::new();
    let mut own: Option<SyntaxNode> = None;
    for child in if_node.children() {
        if child == *body && child.kind() == TWIG_ELSE_IF_BLOCK {
            earlier.extend(own.take());
            break;
        }
        match child.kind() {
            TWIG_IF_BLOCK | TWIG_ELSE_IF_BLOCK => {
                earlier.extend(own.take());
                own = direct_child(&child, TWIG_EXPRESSION);
            }
            TWIG_ELSE_BLOCK => earlier.extend(own.take()),
            BODY if child == *body => break,
            _ => {}
        }
    }
    for condition in earlier {
        result.extend(facts(&condition).when_false);
    }
    if let Some(condition) = own {
        result.extend(facts(&condition).when_true);
    }
}

pub(crate) fn has_enclosing_condition(node: &SyntaxNode) -> bool {
    let mut inner = node.clone();
    for ancestor in node.ancestors().skip(1) {
        match ancestor.kind() {
            TWIG_MACRO => return false,
            TWIG_IF if matches!(inner.kind(), BODY | TWIG_ELSE_IF_BLOCK) => return true,
            TWIG_CONDITIONAL_EXPRESSION => return true,
            TWIG_BINARY_EXPRESSION if ancestor.children().last().as_ref() == Some(&inner) => {
                return true;
            }
            _ => {}
        }
        inner = ancestor;
    }
    false
}

impl PhpAccessResolver<'_> {
    fn conditions_at(&self, root: &SyntaxNode, read: &SyntaxNode) -> Conditions {
        if !has_enclosing_condition(read) {
            return Conditions::new();
        }
        let Some(path) = expression_path(read) else {
            return Conditions::new();
        };
        self.conditions_for_path(root, read, &path)
    }

    fn conditions_for_path(&self, root: &SyntaxNode, read: &SyntaxNode, path: &str) -> Conditions {
        if !has_enclosing_condition(read) {
            return Conditions::new();
        }
        conditions(&Guard {
            read,
            path,
            sets: &self.sets_for(root),
            snapshot: self.snapshot(),
        })
    }

    /// What a variable would mean at an insertion point, before its name
    /// exists in the tree. Use the same branch and shadowing rules as a read.
    pub(crate) fn guarded_name_at(
        &self,
        root: &SyntaxNode,
        anchor: &SyntaxNode,
        name: &str,
        ty: Type,
        optional: bool,
    ) -> Option<Type> {
        let facts = self.conditions_for_path(root, anchor, name);
        if optional
            && !facts.contains(&Fact::Defined)
            && !facts.contains(&Fact::NonNull)
            && LoopBinding::enclosing(anchor, name).is_none()
            && scope(anchor, name).is_none()
        {
            // A definite local assignment replaces even an optional input.
            let sets = self.sets_for(root);
            if !crate::locals::visible_sets(sets.get(name)?, anchor, name).1 {
                return None;
            }
        }
        Some(self.apply_guards(facts, ty))
    }

    /// The refined type for hover, alongside the original declaration.
    pub fn narrowed_type_at(
        &self,
        path: &str,
        root: &SyntaxNode,
        read: &SyntaxNode,
    ) -> Option<Type> {
        let facts = self.conditions_at(root, read);
        if !facts
            .iter()
            .any(|fact| matches!(fact, Fact::NonNull | Fact::InstanceOf(..)))
        {
            return None;
        }
        let original = self.unnarrowed_type(path, root, read);
        let ty = self.apply_guards(facts, original.clone());
        (ty != original
            && !matches!(
                ty.kind(),
                swlsp_php_types::Kind::Unknown | swlsp_php_types::Kind::Never
            ))
        .then_some(ty)
    }

    pub(crate) fn guarded_type(&self, root: &SyntaxNode, read: &SyntaxNode, ty: Type) -> Type {
        self.apply_guards(self.conditions_at(root, read), ty)
    }

    fn apply_guards(&self, facts: Conditions, mut ty: Type) -> Type {
        let relations = self.snapshot().relations();
        for fact in facts {
            match fact {
                Fact::NonNull if crate::inference::is_nullable(&ty) => {
                    ty = crate::inference::without_null(&ty);
                }
                Fact::InstanceOf(name, positive) => {
                    let constraint = Type::named(&name, vec![]);
                    ty = if positive {
                        relations.narrow(&ty, &constraint)
                    } else {
                        relations.without(&ty, &constraint)
                    };
                }
                _ => {}
            }
        }
        ty
    }

    pub(crate) fn guarded_defined(&self, root: &SyntaxNode, read: &SyntaxNode) -> bool {
        self.conditions_at(root, read).contains(&Fact::Defined)
    }

    /// A comparison with the actual slot type takes precedence over the
    /// registered default. Never fall back to a type ruled out by this arm.
    pub(crate) fn guarded_element(
        &self,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
        fallback: impl FnOnce() -> Option<String>,
    ) -> Option<String> {
        let receiver = direct_child(accessor, TWIG_OPERAND)?;
        let conditions = self.conditions_at(root, &receiver);
        let mut positive = conditions.iter().filter_map(|fact| match fact {
            Fact::Element(name, true) => Some(name),
            _ => None,
        });
        let name = positive.next().cloned().or_else(fallback)?;
        if positive.next().is_some() || conditions.contains(&Fact::Element(name.clone(), false)) {
            return None;
        }
        Some(name)
    }
}

/// Whether `node` is evaluated where a null receiver is expected and
/// harmless: the tested side of `is defined`, the left of `??` and the
/// input of `default`.
pub(crate) fn tolerates_null(node: &SyntaxNode) -> bool {
    if in_null_safe_chain(node) {
        return true;
    }
    let mut inner = node.clone();
    for ancestor in node.ancestors().skip(1) {
        match ancestor.kind() {
            TWIG_BINARY_EXPRESSION => {
                let operands = binary_operands(&ancestor);
                if let (Some(operator), [left, right]) = (operator(&ancestor), operands.as_slice())
                    && *left == inner
                {
                    match operator.text() {
                        "??" => return true,
                        "is" | "is not" if test_name(right) == "defined" => return true,
                        _ => {}
                    }
                }
            }
            TWIG_FILTER => {
                if twigquery::filter_name(&ancestor).as_deref() == Some("default")
                    && direct_child(&ancestor, TWIG_OPERAND)
                        .is_some_and(|input| is_descendant_node(node, &input))
                {
                    return true;
                }
            }
            TWIG_VAR | BODY | TWIG_IF_BLOCK | TWIG_ELSE_IF_BLOCK | TWIG_SET_BLOCK => return false,
            _ => {}
        }
        inner = ancestor;
    }
    false
}

/// Whether an accessor is null-safe (`a?.b`).
pub(crate) fn is_null_safe(accessor: &SyntaxNode) -> bool {
    accessor.kind() == TWIG_ACCESSOR
        && accessor
            .children_with_tokens()
            .filter_map(|element| element.into_token())
            .any(|token| token.kind() == TK_QUESTION_MARK)
}

/// Whether `accessor` or an accessor it reads from is null-safe: `?.`
/// short-circuits the rest of its chain.
fn in_null_safe_chain(accessor: &SyntaxNode) -> bool {
    let mut current = accessor.clone();
    loop {
        match current.kind() {
            TWIG_ACCESSOR if is_null_safe(&current) => return true,
            TWIG_ACCESSOR | TWIG_FUNCTION_CALL | TWIG_INDEX_LOOKUP | TWIG_OPERAND
            | TWIG_EXPRESSION => match current.children().next() {
                Some(receiver) => current = receiver,
                None => return false,
            },
            _ => return false,
        }
    }
}
