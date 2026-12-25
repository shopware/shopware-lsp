//! Entity names concatenated from a constant of another definition, such as
//! `ProductFeatureSetDefinition::ENTITY_NAME . '_translation'`.
//!
//! The index stores the expression, not its value: the other definition may
//! be indexed later or change on its own. [`resolve`] fills in the names when
//! the records are read.

use serde::{Deserialize, Serialize};
use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax as php;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};
use swlsp_textutil::eq_ignore_case;

use crate::extension::{ConstantNames, ENTITY_NAME_CONSTANT};
use crate::index::Definition;

/// The key of the records whose name is not known yet. No entity name
/// contains `::`.
pub(crate) const COMPOSED_NAME_KEY: &str = "::composed";

/// How many composed names one name may build on; also ends cycles.
const MAX_DEPTH: usize = 8;

/// A class constant between two literals.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComposedName {
    pub prefix: String,
    pub class: String,
    pub constant: String,
    pub suffix: String,
}

impl ComposedName {
    /// Whether `name` can be the value of the expression.
    pub(crate) fn may_be(&self, name: &str) -> bool {
        name.len() > self.prefix.len() + self.suffix.len()
            && name.starts_with(&self.prefix)
            && name.ends_with(&self.suffix)
    }
}

pub(crate) enum NameExpression {
    Literal(String),
    Composed(ComposedName),
}

/// The concatenation that names the entity of `class` and its range:
/// what `getEntityName()` returns, or the value of `ENTITY_NAME`.
pub(crate) fn name_expression(
    class: &SyntaxNode,
    names: &ConstantNames<'_>,
) -> Option<(NameExpression, TextRange)> {
    let returned = phpquery::methods(class)
        .into_iter()
        .find(|method| phpquery::method_name(method) == "getEntityName")
        .and_then(|method| returned_concatenation(&method));
    let node = returned.or_else(|| {
        phpquery::nodes(class, &[php::PHP_CLASS_CONST_DECLARATION])
            .iter()
            .find_map(constant_concatenation)
    })?;
    Some((evaluate(&node, names)?, node.range_trimmed_trivia()))
}

pub(crate) fn returned_concatenation(method: &SyntaxNode) -> Option<SyntaxNode> {
    phpquery::nodes(method, &[php::PHP_RETURN_STATEMENT])
        .first()?
        .children()
        .find(is_concatenation)
}

fn constant_concatenation(declaration: &SyntaxNode) -> Option<SyntaxNode> {
    // `const A = 'a', B = 'b';` pairs each name with the value after it.
    let mut entity_name = false;
    for child in declaration.children() {
        if child.kind() == php::PHP_NAME {
            entity_name = child.text().to_string().trim() == ENTITY_NAME_CONSTANT;
        } else if entity_name && is_concatenation(&child) {
            return Some(child);
        }
    }
    None
}

fn is_concatenation(node: &SyntaxNode) -> bool {
    node.kind() == php::PHP_BINARY_EXPRESSION
        && node.children_with_tokens().any(|child| {
            child
                .as_token()
                .is_some_and(|token| token.kind() == php::TK_OPERATOR && token.text() == ".")
        })
}

fn evaluate(node: &SyntaxNode, names: &ConstantNames<'_>) -> Option<NameExpression> {
    use NameExpression::{Composed, Literal};

    if is_concatenation(node) {
        let mut operands = node.children();
        let left = evaluate(&operands.next()?, names)?;
        let right = evaluate(&operands.next()?, names)?;
        return Some(match (left, right) {
            (Literal(left), Literal(right)) => Literal(left + &right),
            (Literal(left), Composed(mut name)) => {
                name.prefix.insert_str(0, &left);
                Composed(name)
            }
            (Composed(mut name), Literal(right)) => {
                name.suffix.push_str(&right);
                Composed(name)
            }
            // Two references are more than an entity name needs.
            (Composed(_), Composed(_)) => return None,
        });
    }
    if node.kind() == php::PHP_STRING {
        return Some(Literal(phpquery::string_value(node)));
    }
    let name = names.name(node)?;
    Some(match name.split_once("::") {
        Some((class, constant)) => Composed(ComposedName {
            class: class.to_owned(),
            constant: constant.to_owned(),
            ..ComposedName::default()
        }),
        None => Literal(name),
    })
}

/// The name `definition` has among `definitions`; `None` while the constant
/// it builds on is unknown.
pub(crate) fn resolved_name(definitions: &[Definition], definition: &Definition) -> Option<String> {
    resolved_name_within(definitions, definition, MAX_DEPTH)
}

fn resolved_name_within(
    definitions: &[Definition],
    definition: &Definition,
    depth: usize,
) -> Option<String> {
    let Some(composed) = &definition.composed_name else {
        return (!definition.name.is_empty()).then(|| definition.name.clone());
    };
    let depth = depth.checked_sub(1)?;
    let class = composed.class.trim_start_matches('\\');
    let value = definitions
        .iter()
        .filter(|target| {
            eq_ignore_case(target.fully_qualified_class.trim_start_matches('\\'), class)
        })
        .find_map(|target| {
            target
                .constants
                .get(&composed.constant)
                .cloned()
                .or_else(|| {
                    (composed.constant == ENTITY_NAME_CONSTANT)
                        .then(|| resolved_name_within(definitions, target, depth))?
                })
        })?;
    Some(format!("{}{value}{}", composed.prefix, composed.suffix))
}

/// Names the composed records and drops those whose name stays unknown.
pub(crate) fn resolve(definitions: &mut Vec<Definition>) {
    let names: Vec<(usize, Option<String>)> = definitions
        .iter()
        .enumerate()
        .filter(|(_, definition)| definition.composed_name.is_some())
        .map(|(index, definition)| (index, resolved_name(definitions, definition)))
        .collect();
    if names.is_empty() {
        return;
    }
    for (index, name) in names {
        definitions[index].name = name.unwrap_or_default();
    }
    definitions
        .retain(|definition| definition.composed_name.is_none() || !definition.name.is_empty());
}

#[cfg(test)]
mod tests;
