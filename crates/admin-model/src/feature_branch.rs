//! Template branches Shopware removes with a major version.
//!
//! The Administration renders the old and the new version of a template next
//! to each other, in `v-if` branches on the feature flag of the next major
//! (`feature.isActive('v6.8.0.0')`). Only the branch for the active flag is
//! left once that major is released.

use swlsp_parser_twig::ast::AstNode;
use swlsp_syntax::SyntaxElement;
use swlsp_syntax::rowan::NodeOrToken;

use crate::*;

/// The first two numbers of a Shopware release.
type Major = (u32, u32);

/// `None` when a condition depends on more than the major feature flags.
type Truth = Option<bool>;

/// The lowest major whose feature flag turns off a `v-if` branch around
/// `node`.
pub(crate) fn major_without(node: &SyntaxNode) -> Option<Major> {
    let branches: Vec<Vec<Branch>> = node
        .ancestors()
        .skip(1)
        .filter_map(twigast::HtmlTag::cast)
        .filter_map(|tag| branch_chain(&tag))
        .collect();
    let mut majors: Vec<Major> = branches.iter().flatten().flat_map(Branch::majors).collect();
    majors.sort_unstable();
    majors.dedup();
    majors
        .into_iter()
        .find(|major| branches.iter().any(|chain| !may_render(chain, *major)))
}

/// Text in the form of the `@deprecated` notes of Shopware.
pub(crate) fn removed_with_major((major, minor): Major) -> String {
    format!(
        "tag:v{major}.{minor}.0 - Only rendered while the feature flag v{major}.{minor}.0.0 is \
         off, so it is removed with Shopware {major}.{minor}"
    )
}

/// One element of a `v-if` chain; `None` stands for `v-else`.
struct Branch(Option<SyntaxNode>);

impl Branch {
    fn majors(&self) -> Vec<Major> {
        self.0
            .iter()
            .flat_map(|condition| jsquery::nodes(condition, &[jssyntax::JS_CALL_EXPRESSION]))
            .filter_map(|call| checked_major(&call))
            .collect()
    }

    fn truth(&self, major: Major) -> Truth {
        match &self.0 {
            Some(condition) => condition
                .children()
                .next()
                .and_then(|statement| truth(&statement, major)),
            None => Some(true),
        }
    }
}

/// Whether the last branch of `chain` can render while the flag of `major`
/// is active: its condition is not off, and no earlier one is on.
fn may_render(chain: &[Branch], major: Major) -> bool {
    let Some((last, earlier)) = chain.split_last() else {
        return true;
    };
    last.truth(major) != Some(false)
        && earlier
            .iter()
            .all(|branch| branch.truth(major) != Some(true))
}

/// The `v-if` chain up to `tag`, first branch first. `None` for an element
/// without a condition.
fn branch_chain(tag: &twigast::HtmlTag) -> Option<Vec<Branch>> {
    let mut chain = Vec::new();
    let mut current = tag.clone();
    loop {
        let (directive, condition) = condition_of(&current)?;
        chain.push(Branch(condition));
        if directive == "v-if" {
            break;
        }
        let Some(previous) = previous_element(current.syntax()) else {
            break;
        };
        if condition_of(&previous).is_none_or(|(directive, _)| directive == "v-else") {
            break;
        }
        current = previous;
    }
    chain.reverse();
    Some(chain)
}

fn condition_of(tag: &twigast::HtmlTag) -> Option<(String, Option<SyntaxNode>)> {
    tag.starting_tag()?.attributes().find_map(|attribute| {
        let name = attribute.name()?.text().to_owned();
        match name.as_str() {
            "v-else" => Some((name, None)),
            "v-if" | "v-else-if" => {
                let value = attribute.value()?.syntax().text().to_string();
                let value = value.trim();
                let value = value
                    .strip_prefix(['"', '\''])
                    .and_then(|value| value.strip_suffix(['"', '\'']))
                    .unwrap_or(value);
                Some((name, Some(swlsp_parser_js::parse(value).tree.root())))
            }
            _ => None,
        }
    })
}

/// The element before `node` with only whitespace and comments in between,
/// which is where Vue looks for the start of a chain. Twig block tags are
/// gone by then, so they do not separate elements.
fn previous_element(node: &SyntaxNode) -> Option<twigast::HtmlTag> {
    let mut position: SyntaxElement = NodeOrToken::Node(node.clone());
    loop {
        let previous = match &position {
            NodeOrToken::Node(node) => node.prev_sibling_or_token(),
            NodeOrToken::Token(token) => token.prev_sibling_or_token(),
        };
        let Some(previous) = previous else {
            let parent = match &position {
                NodeOrToken::Node(node) => node.parent(),
                NodeOrToken::Token(token) => token.parent(),
            }?;
            if !matches!(parent.kind(), twigsyntax::BODY | twigsyntax::TWIG_BLOCK) {
                return None;
            }
            position = NodeOrToken::Node(parent);
            continue;
        };
        position = previous;
        // Step into a block, and out again if it holds nothing.
        while let NodeOrToken::Node(node) = &position {
            match node.kind() {
                twigsyntax::HTML_TAG => return twigast::HtmlTag::cast(node.clone()),
                twigsyntax::TWIG_BLOCK | twigsyntax::BODY => {
                    let Some(last) = node.last_child_or_token() else {
                        break;
                    };
                    position = last;
                }
                twigsyntax::TWIG_COMMENT
                | twigsyntax::HTML_COMMENT
                | twigsyntax::TWIG_STARTING_BLOCK
                | twigsyntax::TWIG_ENDING_BLOCK => break,
                _ => return None,
            }
        }
        if let NodeOrToken::Token(token) = &position
            && !token.text().trim().is_empty()
        {
            return None;
        }
    }
}

/// The value of a condition while the flag of `major` is active. Decides only
/// feature checks combined with `!`, `&&` and `||`.
fn truth(node: &SyntaxNode, major: Major) -> Truth {
    match node.kind() {
        jssyntax::JS_CALL_EXPRESSION => {
            checked_major(node).and_then(|checked| (checked <= major).then_some(true))
        }
        jssyntax::JS_UNARY_EXPRESSION => {
            let negated = node
                .children_with_tokens()
                .filter_map(|element| element.into_token())
                .any(|token| token.text() == "!");
            let operand = truth(&node.children().next()?, major)?;
            negated.then_some(!operand)
        }
        jssyntax::JS_EXPRESSION_STATEMENT | jssyntax::JS_PARENTHESIZED => {
            operators_truth(node, major)
        }
        _ => None,
    }
}

/// The parser keeps operands and operators as flat siblings.
fn operators_truth(node: &SyntaxNode, major: Major) -> Truth {
    // The groups between `||`, each with its operands between `&&`.
    let mut groups: Vec<Vec<Vec<SyntaxNode>>> = vec![vec![Vec::new()]];
    let mut decided = vec![vec![true]];
    for element in node.children_with_tokens() {
        let token = match element {
            NodeOrToken::Node(node) => {
                groups.last_mut()?.last_mut()?.push(node);
                continue;
            }
            NodeOrToken::Token(token) => token,
        };
        match token.kind() {
            jssyntax::TK_OPERATOR => match token.text() {
                "||" => {
                    groups.push(vec![Vec::new()]);
                    decided.push(vec![true]);
                }
                "&&" => {
                    groups.last_mut()?.push(Vec::new());
                    decided.last_mut()?.push(true);
                }
                "??" => return None,
                _ => *decided.last_mut()?.last_mut()? = false,
            },
            jssyntax::TK_QUESTION | jssyntax::TK_COMMA => return None,
            _ => {}
        }
    }
    let operand_truth = |operand: &[SyntaxNode], decided: bool| match operand {
        [node] if decided => truth(node, major),
        _ => None,
    };
    let mut result = Some(false);
    for (group, decided) in groups.iter().zip(&decided) {
        let value = group
            .iter()
            .zip(decided)
            .map(|(operand, decided)| operand_truth(operand, *decided))
            .fold(Some(true), and);
        result = not(and(not(result), not(value)));
    }
    result
}

fn not(value: Truth) -> Truth {
    value.map(|value| !value)
}

fn and(left: Truth, right: Truth) -> Truth {
    match (left, right) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

/// The major of a `feature.isActive('v6.8.0.0')` call; `V6_8_0_0` is the
/// same flag.
fn checked_major(call: &SyntaxNode) -> Option<Major> {
    let name = jsquery::call_name(call)?.to_ascii_lowercase();
    let object = name.strip_suffix(".isactive")?;
    let object = object.rsplit('.').next().unwrap_or(object);
    if object.trim_start_matches('$') != "feature" {
        return None;
    }
    let flag = jsquery::string_value(&jsquery::string_argument(call, 0)?).to_ascii_lowercase();
    let mut parts = flag.strip_prefix('v')?.split(['.', '_']);
    let mut number = || parts.next()?.parse::<u32>().ok();
    let major = (number()?, number()?);
    (number()? == 0 && number()? == 0 && parts.next().is_none()).then_some(major)
}
