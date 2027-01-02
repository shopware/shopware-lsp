//! A literal compared with a call whose result comes from class constants:
//! `$response->getStatusCode() === 200` reads better with `Response::HTTP_OK`.

mod constants;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use swlsp_ide_php_support::diagnostics::common::{local_call_argument, unwrap_php_parentheses};
use swlsp_ide_php_support::diagnostics::{
    PhpEditPlan, PhpRule, PhpRuleContext, PhpRuleSet, PhpSnippet, ProblemPhpEditExt as _,
};
use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Inspection, InspectionSpec, Problem, RuleSpec};
use swlsp_parser_php::{query, syntax::*};
use swlsp_php::PhpIndex;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_textutil::lowercase;

use constants::{ConstantRef, Constants};

const RULE: RuleSpec = RuleSpec::hint(
    "php.useConstant",
    "Compare with the constant instead of its value. The quick fix writes the constant and \
     imports its class.",
)
.exceptions(
    "Checked are ===, !==, ==, !=, match arms, switch cases, in_array() with a literal list and \
     PHPUnit's assertSame(), assertEquals() and their negations. The constants of a method come \
     from its PHPDoc (@return self::STATUS_*), from expectedReturnValues() in .phpstorm.meta.php, \
     from return statements such as return self::NAME, and from a built-in list for HTTP status \
     codes and request methods. Return statements are ignored in assertions, where the literal is \
     the expected value of the constant. Not reported: ranges such as >= 400, a value that \
     several constants share, and deprecated or inaccessible constants.",
)
.opt_out("Disable diagnostics.rules.php.useConstant.");

const INSPECTION: InspectionSpec = InspectionSpec::new(
    "php.use_constant",
    "Suggests class constants for literals compared with a method's result.",
    "php",
    &[LanguageId::Php],
    "shopware-php",
);

const ASSERTIONS: [&str; 4] = [
    "assertsame",
    "assertnotsame",
    "assertequals",
    "assertnotequals",
];

pub(crate) fn new_use_constant(php: Option<PhpIndex>) -> Arc<dyn Inspection> {
    PhpRuleSet::new(INSPECTION, php)
        .with_rule(UseConstant)
        .into_inspection()
}

struct UseConstant;

/// Where a literal meets the call it is compared with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Site {
    Code,
    Assertion,
}

impl PhpRule for UseConstant {
    fn rules(&self) -> &'static [RuleSpec] {
        &[RULE]
    }

    fn needs_php_index(&self) -> bool {
        true
    }

    fn check(&self, ctx: &PhpRuleContext<'_>, out: &mut Vec<Problem>) -> Result<(), BoxError> {
        let mut comparisons = Vec::new();
        for node in ctx.root.descendants() {
            collect(&node, ctx, &mut comparisons);
        }
        if comparisons.is_empty() {
            return Ok(());
        }
        let Some(state) = ctx.analysis()? else {
            return Ok(());
        };
        let mut constants = Constants::new(state);
        for (call, literal, site) in comparisons {
            ctx.ctx.check()?;
            let Some(value) = swlsp_php_literal::backing_literal(&literal) else {
                continue;
            };
            let class = enclosing_class(ctx, &literal);
            let Some(constant) =
                constants.matching(&call, &value, site == Site::Assertion, class.as_deref())
            else {
                continue;
            };
            out.push(problem(ctx, &literal, &constant, class.as_deref()));
        }
        Ok(())
    }
}

fn problem(
    ctx: &PhpRuleContext<'_>,
    literal: &SyntaxNode,
    constant: &ConstantRef,
    enclosing: Option<&str>,
) -> Problem {
    let name = &constant.name;
    let (shown, snippet) = if enclosing == Some(constant.class.as_str()) {
        let text = format!("self::{name}");
        (text.clone(), PhpSnippet::raw(text))
    } else {
        let short = constant.class.rsplit('\\').next().unwrap_or_default();
        (
            format!("{short}::{name}"),
            PhpSnippet::class_const(constant.class.as_str(), name),
        )
    };
    Problem::from_rule(
        &RULE,
        literal.range_trimmed_trivia(),
        format!("Use {shown} instead of {}", ctx.node_text(literal)),
    )
    .with_element(literal.clone())
    .with_php_edit(PhpEditPlan::new(format!("Use {shown}")).replace_node(literal, snippet))
}

/// The class around `node`; `None` outside classes, in traits, whose `self`
/// is the using class, and in anonymous classes.
fn enclosing_class(ctx: &PhpRuleContext<'_>, node: &SyntaxNode) -> Option<String> {
    let class = node.ancestors().find(|node| {
        matches!(
            node.kind(),
            PHP_CLASS_DECLARATION
                | PHP_INTERFACE_DECLARATION
                | PHP_ENUM_DECLARATION
                | PHP_TRAIT_DECLARATION
                | PHP_ANONYMOUS_CLASS
        )
    })?;
    if matches!(class.kind(), PHP_TRAIT_DECLARATION | PHP_ANONYMOUS_CLASS) {
        return None;
    }
    let name = query::class_name(&class);
    Some(if ctx.namespace().is_empty() {
        name
    } else {
        format!("{}\\{name}", ctx.namespace())
    })
}

type Comparison = (SyntaxNode, SyntaxNode, Site);

fn collect(node: &SyntaxNode, ctx: &PhpRuleContext<'_>, out: &mut Vec<Comparison>) {
    match node.kind() {
        PHP_BINARY_EXPRESSION => {
            let equality = node
                .children_with_tokens()
                .filter_map(|element| element.into_token())
                .any(|token| matches!(token.text(), "===" | "!==" | "==" | "!="));
            let mut operands = node.children();
            if equality && let (Some(left), Some(right)) = (operands.next(), operands.next()) {
                pair(&left, &right, Site::Code, out);
            }
        }
        PHP_MATCH_EXPRESSION => {
            for arm in node.children().filter(|node| node.kind() == PHP_MATCH_ARM) {
                let conditions = arm
                    .children_with_tokens()
                    .take_while(|element| element.kind() != TK_ARROW)
                    .filter_map(|element| element.into_node());
                subject_pairs(node, conditions, out);
            }
        }
        PHP_SWITCH_STATEMENT => {
            let cases = node
                .children()
                .filter(|node| node.kind() == PHP_CASE_CLAUSE)
                .filter_map(|case| case.children().next());
            subject_pairs(node, cases, out);
        }
        PHP_FUNCTION_CALL if ctx.global_function_name(node).as_deref() == Some("in_array") => {
            if let Some(needle) = local_call_argument(node, "needle", 0)
                && let Some(haystack) = local_call_argument(node, "haystack", 1)
                && haystack.kind() == PHP_ARRAY
            {
                for item in query::array_items(&haystack) {
                    if let Some(value) = query::array_item_value(&item) {
                        pair(&needle, &value, Site::Code, out);
                    }
                }
            }
        }
        PHP_MEMBER_CALL | PHP_SCOPED_CALL
            if ASSERTIONS.contains(&lowercase(&query::call_method_name(node)).as_str()) =>
        {
            if let Some(expected) = local_call_argument(node, "expected", 0)
                && let Some(actual) = local_call_argument(node, "actual", 1)
            {
                pair(&expected, &actual, Site::Assertion, out);
            }
        }
        _ => {}
    }
}

fn subject_pairs(
    node: &SyntaxNode,
    values: impl Iterator<Item = SyntaxNode>,
    out: &mut Vec<Comparison>,
) {
    if let Some(subject) = node.child_node_of_kind(PHP_PARENTHESIZED) {
        for value in values {
            pair(&subject, &value, Site::Code, out);
        }
    }
}

fn pair(left: &SyntaxNode, right: &SyntaxNode, site: Site, out: &mut Vec<Comparison>) {
    let (left, right) = (unwrap_php_parentheses(left), unwrap_php_parentheses(right));
    if is_call(&left) && is_literal(&right) {
        out.push((left, right, site));
    } else if is_call(&right) && is_literal(&left) {
        out.push((right, left, site));
    }
}

fn is_call(node: &SyntaxNode) -> bool {
    matches!(
        node.kind(),
        PHP_MEMBER_CALL | PHP_SCOPED_CALL | PHP_FUNCTION_CALL
    )
}

fn is_literal(node: &SyntaxNode) -> bool {
    matches!(node.kind(), PHP_STRING | PHP_NUMBER | PHP_UNARY_EXPRESSION)
}
