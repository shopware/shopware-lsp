//! Finite DAL input choices. Keep PHP references symbolic so callers can
//! resolve them against the same live PHP snapshot as other IDE features.
use serde::{Deserialize, Serialize};
use swlsp_parser_php::{query, syntax::*};
use swlsp_php_types::{Kind, Type};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use super::FieldFlags;
use crate::index::ClassResolver;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum WriteOptions {
    /// EnumField takes any one case as a representative of its backed enum.
    Enum {
        class: String,
        case: String,
        /// An explicit strict subset of the backing values.
        restriction: Vec<WriteChoice>,
    },
    Choices {
        values: Vec<WriteChoice>,
        /// Only a complete literal list with an explicit true flag can
        /// reject other values. Partial lists are completion hints.
        strict: bool,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum WriteChoice {
    String(String),
    Integer(i64),
    Float(String),
    Constant { class: String, name: String },
}

impl WriteChoice {
    pub fn literal(ty: &Type) -> Option<Self> {
        match ty.kind() {
            Kind::LiteralString => Some(Self::String(ty.name().to_owned())),
            Kind::LiteralInt => {
                let value = ty.name().parse::<i64>().ok()?;
                // An octal constant is not the decimal value of its digits.
                (value.to_string() == ty.name().trim_start_matches('+'))
                    .then_some(Self::Integer(value))
            }
            Kind::LiteralFloat => {
                let value = ty.name().parse::<f64>().ok()?;
                value.is_finite().then(|| Self::Float(value.to_string()))
            }
            _ => None,
        }
    }
}

impl FieldFlags {
    pub(crate) fn write_options(
        &self,
        field: &SyntaxNode,
        kind: &str,
        resolver: &ClassResolver,
    ) -> Option<WriteOptions> {
        if self.runtime || self.computed || self.protected {
            return None;
        }
        let choice = self
            .choice
            .as_ref()
            .and_then(|flag| choices(flag, resolver));
        if kind == "EnumField" {
            let (class, case) = reference(&query::argument_expression(field, 2)?, resolver)?;
            let restriction = match choice {
                Some((values, true)) => values,
                _ => Vec::new(),
            };
            return Some(WriteOptions::Enum {
                class,
                case,
                restriction,
            });
        }
        let (values, strict) = choice?;
        Some(WriteOptions::Choices { values, strict })
    }
}

fn choices(flag: &SyntaxNode, resolver: &ClassResolver) -> Option<(Vec<WriteChoice>, bool)> {
    let mut array = None;
    let mut strict = false;
    for (index, argument) in query::arguments(flag).enumerate() {
        match (query::argument_name(&argument).as_str(), index) {
            ("choices", _) | ("", 0) => array = query::argument_expression(flag, index),
            ("strict", _) | ("", 1) => {
                strict = query::argument_expression(flag, index).is_some_and(|node| {
                    node.kind() == PHP_BOOLEAN
                        && node.text().to_string().trim().eq_ignore_ascii_case("true")
                });
            }
            _ => return None,
        }
    }
    let array = array.filter(|node| node.kind() == PHP_ARRAY)?;
    let mut values = Vec::new();
    for item in query::array_items(&array) {
        // Key collisions or spreads can change the effective set.
        if query::array_item_key(&item).is_some() || item.child_token_of_kind(TK_ELLIPSIS).is_some()
        {
            strict = false;
        }
        if let Some(value) = query::array_item_value(&item).and_then(|v| choice(&v, resolver)) {
            values.push(value);
        } else {
            strict = false;
        }
    }
    (!values.is_empty()).then_some((values, strict))
}

fn choice(value: &SyntaxNode, resolver: &ClassResolver) -> Option<WriteChoice> {
    if let Some(ty) = swlsp_php_literal::backing_literal(value) {
        return WriteChoice::literal(&ty);
    }
    if matches!(value.kind(), PHP_NUMBER | PHP_UNARY_EXPRESSION) {
        let raw = value.text().to_string();
        let decimal = raw.trim().replace('_', "");
        if decimal.contains(['.', 'e', 'E']) {
            let number = decimal.parse::<f64>().ok()?;
            return number
                .is_finite()
                .then(|| WriteChoice::Float(number.to_string()));
        }
    }
    let (class, name) = reference(value, resolver)?;
    Some(WriteChoice::Constant { class, name })
}

fn reference(value: &SyntaxNode, resolver: &ClassResolver) -> Option<(String, String)> {
    if !matches!(value.kind(), PHP_SCOPED_ACCESS | PHP_MEMBER_ACCESS) {
        return None;
    }
    value.child_token_of_kind(TK_SCOPE_RESOLUTION)?;
    let mut parts = value.children();
    let class = query::name_value(&parts.next()?);
    let name = query::name_value(&parts.next()?);
    if parts.next().is_some()
        || class.is_empty()
        || name.is_empty()
        || name.eq_ignore_ascii_case("class")
    {
        return None;
    }
    let class = match class.strip_prefix('\\') {
        Some(qualified) => qualified.to_owned(),
        None => resolver.resolve(&class),
    };
    Some((class, name))
}
