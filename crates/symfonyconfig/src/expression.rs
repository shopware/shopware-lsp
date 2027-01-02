//! Static values of the arguments in a configuration tree.

use swlsp_parser_php::query as php;
use swlsp_parser_php::syntax::{
    PHP_ARRAY, PHP_BINARY_EXPRESSION, PHP_BOOLEAN, PHP_FUNCTION_CALL, PHP_MEMBER_ACCESS, PHP_NAME,
    PHP_NULL, PHP_NUMBER, PHP_SCOPED_CALL, PHP_STRING, PHP_UNARY_EXPRESSION, TK_SCOPE_RESOLUTION,
};
use swlsp_php::NameResolver;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_textutil::lowercase;
use swlsp_uriutil::filepath;

use crate::option::{OptionDefault, OptionValue, yaml_string};
use crate::parser::static_config_string;

/// The longest computed default that is kept as its source.
const MAX_SOURCE: usize = 80;

pub(crate) struct Expressions<'a> {
    resolver: &'a NameResolver,
    /// What `self` stands for.
    class: String,
}

impl<'a> Expressions<'a> {
    pub fn new(class: &SyntaxNode, resolver: &'a NameResolver) -> Self {
        Self {
            resolver,
            class: unprefixed(resolver.resolve(&php::class_name(class))),
        }
    }

    pub fn default(&self, expression: &SyntaxNode) -> Option<OptionDefault> {
        literal(expression).map(OptionDefault::Yaml).or_else(|| {
            let source = php::node_text(expression);
            let source = source.split_whitespace().collect::<Vec<_>>().join(" ");
            (!source.is_empty() && source.chars().count() <= MAX_SOURCE)
                .then_some(OptionDefault::Php(source))
        })
    }

    /// The values that `->values()` or `->enumFqcn()` allows. A computed list
    /// counts as the enum whose cases it reads.
    pub fn values(&self, expression: &SyntaxNode) -> Vec<OptionValue> {
        if expression.kind() == PHP_ARRAY {
            return php::array_items(expression)
                .iter()
                .filter_map(php::array_item_value)
                .filter_map(|value| {
                    literal(&value)
                        .map(OptionValue::Yaml)
                        .or_else(|| self.constant(&value))
                })
                .collect();
        }
        if let Some((class, name)) = self.scoped_name(expression)
            && name.eq_ignore_ascii_case("class")
        {
            return vec![OptionValue::Enum(class)];
        }
        php::nodes(expression, &[PHP_SCOPED_CALL])
            .iter()
            .filter(|call| {
                matches!(
                    lowercase(&php::call_method_name(call)).as_str(),
                    "cases" | "values"
                )
            })
            .find_map(|call| {
                Some(vec![OptionValue::Enum(
                    self.class_name(&php::call_receiver(call)?)?,
                )])
            })
            .unwrap_or_default()
    }

    /// `Class::NAME`, or the value of an enum case behind `->value`.
    fn constant(&self, expression: &SyntaxNode) -> Option<OptionValue> {
        let (class, name) = self
            .scoped_name(expression)
            .or_else(|| self.scoped_name(&expression.children().next()?))?;
        Some(OptionValue::Constant { class, name })
    }

    fn scoped_name(&self, expression: &SyntaxNode) -> Option<(String, String)> {
        if expression.kind() != PHP_MEMBER_ACCESS
            || expression
                .child_token_of_kind(TK_SCOPE_RESOLUTION)
                .is_none()
        {
            return None;
        }
        let mut children = expression.children();
        let class = self.class_name(&children.next()?)?;
        Some((class, php::node_text(&children.next()?).trim().to_owned()))
    }

    fn class_name(&self, node: &SyntaxNode) -> Option<String> {
        if node.kind() != PHP_NAME {
            return None;
        }
        let name = php::node_text(node).trim().to_owned();
        if matches!(lowercase(&name).as_str(), "self" | "static") {
            return Some(self.class.clone());
        }
        Some(unprefixed(self.resolver.resolve(&name)))
    }
}

fn unprefixed(name: String) -> String {
    name.strip_prefix('\\').map(str::to_owned).unwrap_or(name)
}

/// A literal as YAML.
fn literal(expression: &SyntaxNode) -> Option<String> {
    match expression.kind() {
        PHP_BOOLEAN | PHP_NULL => Some(lowercase(php::node_text(expression).trim())),
        PHP_NUMBER | PHP_UNARY_EXPRESSION => {
            let number = php::node_text(expression).trim().replace('_', "");
            swlsp_parser_yaml::query::is_yaml_float(&number).then_some(number)
        }
        _ => static_text(expression).map(|text| yaml_string(&text)),
    }
}

/// The file that `expression` names in the PHP file `file`, relative to it.
pub(crate) fn file_path(expression: &SyntaxNode, file: &str) -> Option<String> {
    let directory = filepath::dir(file);
    let path = match expression.kind() {
        PHP_BINARY_EXPRESSION if php::expression_operator(expression) == "." => {
            let mut parts = expression.children();
            let (base, rest) = (parts.next()?, static_text(&parts.next()?)?);
            let path = format!("{}{rest}", directory_of(&base, &directory)?);
            return Some(filepath::clean(&path));
        }
        _ => static_text(expression)?,
    };
    Some(if filepath::is_abs(&path) {
        filepath::clean(&path)
    } else {
        filepath::join(&[&directory, &path])
    })
}

/// `__DIR__`, or `dirname()` of it.
fn directory_of(expression: &SyntaxNode, directory: &str) -> Option<String> {
    if expression.kind() == PHP_NAME {
        return (php::node_text(expression).trim() == "__DIR__").then(|| directory.to_owned());
    }
    if expression.kind() != PHP_FUNCTION_CALL
        || php::call_name(expression).trim_start_matches('\\') != "dirname"
    {
        return None;
    }
    let levels = match php::argument_expression(expression, 1) {
        Some(levels) => php::node_text(&levels).trim().parse().ok()?,
        None => 1_u8,
    };
    let inner = directory_of(&php::argument_expression(expression, 0)?, directory)?;
    Some((0..levels).fold(inner, |path, _| filepath::dir(&path)))
}

/// The text of a string literal, or of several joined with `.`.
pub(crate) fn static_text(expression: &SyntaxNode) -> Option<String> {
    match expression.kind() {
        PHP_STRING => {
            let text = static_config_string(expression)?;
            Some(unescaped(
                &text,
                php::node_text(expression).trim().starts_with('"'),
            ))
        }
        PHP_BINARY_EXPRESSION if php::expression_operator(expression) == "." => expression
            .children()
            .map(|part| static_text(&part))
            .collect(),
        _ => None,
    }
}

/// Resolves the escapes that occur in descriptions; the others stay.
fn unescaped(text: &str, double_quoted: bool) -> String {
    let mut result = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(char) = chars.next() {
        let escaped = match (char, chars.peek()) {
            ('\\', Some('\\')) => '\\',
            ('\\', Some('\'')) if !double_quoted => '\'',
            ('\\', Some('"')) if double_quoted => '"',
            ('\\', Some('$')) if double_quoted => '$',
            ('\\', Some('n')) if double_quoted => '\n',
            _ => {
                result.push(char);
                continue;
            }
        };
        chars.next();
        result.push(escaped);
    }
    result
}
