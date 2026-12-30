//! The cookie arrays of a provider: finding the literal behind a constant,
//! property, helper method or variable, and reading its fields.

use std::collections::HashMap;

use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::{
    PHP_ARRAY, PHP_ARRAY_ACCESS, PHP_ASSIGNMENT_EXPRESSION, PHP_BINARY_EXPRESSION, PHP_BOOLEAN,
    PHP_CLASS_CONST_DECLARATION, PHP_FUNCTION_CALL, PHP_MEMBER_ACCESS, PHP_MEMBER_CALL, PHP_NAME,
    PHP_NULL, PHP_NUMBER, PHP_PARENTHESIZED, PHP_RETURN_STATEMENT, PHP_SCOPED_ACCESS, PHP_STRING,
    PHP_VARIABLE, TK_ELLIPSIS,
};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_textutil::eq_ignore_case;

/// The source of `node` without whitespace and comments, for comparisons.
pub(super) fn compact(node: &SyntaxNode) -> String {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| token.text().to_owned())
        .collect()
}

pub(super) fn trimmed_text(node: &SyntaxNode) -> String {
    let text = node.text().to_string();
    let start = u32::from(node.range_trimmed_trivia().start() - node.text_range().start());
    text[start as usize..].trim_end().to_owned()
}

pub(super) fn unwrap_parentheses(node: &SyntaxNode) -> SyntaxNode {
    let mut node = node.clone();
    while node.kind() == PHP_PARENTHESIZED {
        let Some(inner) = node.children().next() else {
            break;
        };
        node = inner;
    }
    node
}

pub(super) fn is_member(node: &SyntaxNode) -> bool {
    matches!(node.kind(), PHP_MEMBER_ACCESS | PHP_SCOPED_ACCESS)
}

pub(super) fn has_variables(node: &SyntaxNode) -> bool {
    phpquery::nodes(node, &[PHP_VARIABLE])
        .iter()
        .any(|variable| phpquery::variable_name(variable) != "this")
}

/// The name in `self::NAME` or `static::NAME`.
fn own_constant(node: &SyntaxNode) -> Option<String> {
    let text = compact(node);
    let name = text
        .strip_prefix("self::")
        .or_else(|| text.strip_prefix("static::"))?;
    (is_member(node) && !name.starts_with('$') && name != "class").then(|| name.to_owned())
}

/// The name in `$this->name` or `self::$name`.
fn own_property(node: &SyntaxNode) -> Option<String> {
    let text = compact(node);
    let name = text
        .strip_prefix("$this->")
        .or_else(|| text.strip_prefix("self::$"))
        .or_else(|| text.strip_prefix("static::$"))?;
    is_member(node).then(|| name.to_owned())
}

/// The members of the class whose values the cookie arrays refer to.
pub(super) struct Members {
    class: SyntaxNode,
}

/// Local variables holding an array literal.
pub(super) type Locals = HashMap<String, SyntaxNode>;

impl Members {
    pub fn new(class: &SyntaxNode) -> Self {
        Self {
            class: class.clone(),
        }
    }

    pub fn method(&self, name: &str) -> Option<SyntaxNode> {
        phpquery::methods(&self.class)
            .into_iter()
            .find(|method| eq_ignore_case(&phpquery::method_name(method), name))
    }

    fn body_children(&self) -> impl Iterator<Item = SyntaxNode> + use<> {
        phpquery::class_body(&self.class)
            .into_iter()
            .flat_map(|body| body.children())
    }

    fn constant(&self, name: &str) -> Option<SyntaxNode> {
        self.body_children()
            .filter(|member| member.kind() == PHP_CLASS_CONST_DECLARATION)
            .find_map(|declaration| {
                let children: Vec<SyntaxNode> = declaration.children().collect();
                children
                    .windows(2)
                    .find(|pair| pair[0].kind() == PHP_NAME && compact(&pair[0]) == name)
                    .map(|pair| pair[1].clone())
            })
    }

    /// The default of a private property that is never written.
    fn property(&self, name: &str) -> Option<SyntaxNode> {
        let declaration = phpquery::properties(&self.class)
            .into_iter()
            .find(|property| {
                phpquery::declaration_visibility(property) == "private"
                    && phpquery::property_variables(property)
                        .iter()
                        .any(|variable| phpquery::variable_name(variable) == name)
            })?;
        let written = phpquery::nodes(&self.class, &[PHP_ASSIGNMENT_EXPRESSION])
            .iter()
            .filter_map(|assignment| assignment.children().next())
            .any(|mut target| {
                while target.kind() == PHP_ARRAY_ACCESS {
                    let Some(base) = target.children().next() else {
                        break;
                    };
                    target = base;
                }
                own_property(&target).as_deref() == Some(name)
            });
        let value = declaration.children().last()?;
        (!written && value.kind() == PHP_ARRAY).then_some(value)
    }

    /// The array literal `node` stands for.
    pub fn array(&self, node: &SyntaxNode, locals: &Locals) -> Option<SyntaxNode> {
        self.array_at_depth(node, locals, 0)
    }

    fn array_at_depth(
        &self,
        node: &SyntaxNode,
        locals: &Locals,
        depth: usize,
    ) -> Option<SyntaxNode> {
        let node = unwrap_parentheses(node);
        if depth > 8 {
            return None;
        }
        let value = match node.kind() {
            PHP_ARRAY => return Some(node),
            PHP_VARIABLE => locals.get(&phpquery::variable_name(&node)).cloned()?,
            PHP_MEMBER_CALL => {
                let text = compact(&node);
                let name = text.strip_prefix("$this->")?.strip_suffix("()")?;
                let value = single_return(&self.method(name)?)?;
                if has_variables(&value) {
                    return None;
                }
                value
            }
            PHP_ARRAY_ACCESS => {
                let mut parts = node.children();
                let base = self.array_at_depth(&parts.next()?, locals, depth + 1)?;
                let key = parts.next().filter(|key| key.kind() == PHP_STRING)?;
                field(&base, &phpquery::string_value(&key))?
            }
            _ => match own_constant(&node) {
                Some(name) => self.constant(&name)?,
                None => self.property(&own_property(&node)?)?,
            },
        };
        self.array_at_depth(&value, locals, depth + 1)
    }

    /// `node`, or the string literal behind `self::GROUP['snippet_name']`.
    pub fn scalar(&self, node: &SyntaxNode, locals: &Locals) -> Option<SyntaxNode> {
        let node = unwrap_parentheses(node);
        if node.kind() != PHP_ARRAY_ACCESS {
            return Some(node);
        }
        let mut parts = node.children();
        let base = self.array(&parts.next()?, locals)?;
        let key = parts.next().filter(|key| key.kind() == PHP_STRING)?;
        field(&base, &phpquery::string_value(&key))
    }

    /// The items of a list literal, each resolved to an array literal.
    pub fn list(&self, node: &SyntaxNode, locals: &Locals) -> Option<Vec<SyntaxNode>> {
        let array = self.array(node, locals)?;
        let mut result = Vec::new();
        for item in phpquery::array_items(&array) {
            if phpquery::array_item_key(&item).is_some() {
                return None;
            }
            let value = phpquery::array_item_value(&item)?;
            if is_spread(&item) {
                result.extend(self.list(&value, locals)?);
            } else {
                result.push(self.array(&value, locals)?);
            }
        }
        Some(result)
    }

    /// Whether `node` is a constant of the class with a string literal value.
    fn is_string_constant(&self, node: &SyntaxNode) -> bool {
        own_constant(node)
            .and_then(|name| self.constant(&name))
            .is_some_and(|value| value.kind() == PHP_STRING)
    }

    /// `node` as an expression for a nullable string property. The provider
    /// contract casts with `(string)` and treats `''` as absent.
    fn string(&self, node: &SyntaxNode) -> Option<String> {
        let node = unwrap_parentheses(node);
        let text = trimmed_text(&node);
        match node.kind() {
            PHP_STRING if text.len() == 2 => None,
            PHP_NULL => None,
            PHP_BOOLEAN => eq_ignore_case(&compact(&node), "true").then(|| "'1'".to_owned()),
            PHP_NUMBER if text.bytes().all(|byte| byte.is_ascii_digit()) => {
                Some(format!("'{text}'"))
            }
            PHP_STRING => Some(text),
            _ if is_concatenation(&node) || self.is_string_constant(&node) => Some(text),
            _ => Some(cast("string", &node)),
        }
    }

    pub fn entry(&self, array: &SyntaxNode) -> Option<Entry> {
        let fields = Fields::read(array)?;
        Some(Entry {
            cookie: trimmed_text(fields.get("cookie")?),
            name: fields.get("snippet_name").and_then(|it| self.string(it)),
            description: fields
                .get("snippet_description")
                .and_then(|it| self.string(it)),
            value: fields.get("value").and_then(|it| self.string(it)),
            expiration: fields.get("expiration").and_then(integer),
            hidden: fields.get("hidden").and_then(boolean),
        })
    }

    pub fn group(&self, array: &SyntaxNode, locals: &Locals) -> Option<Group> {
        let fields = Fields::read(array)?;
        let name = self.scalar(fields.get("snippet_name")?, locals)?;
        let cookie = fields.get("cookie").and_then(|it| self.string(it));
        let entries = match fields.get("entries") {
            Some(entries) => self
                .list(entries, locals)?
                .iter()
                .map(|entry| self.entry(entry))
                .collect::<Option<Vec<_>>>()?,
            None => Vec::new(),
        };
        // A group is either a cookie itself or a list of cookies.
        if cookie.is_some() != entries.is_empty() {
            return None;
        }
        Some(Group {
            name: trimmed_text(&name),
            required: fields.get("isRequired").and_then(boolean),
            description: fields
                .get("snippet_description")
                .and_then(|it| self.string(it)),
            cookie,
            value: fields.get("value").and_then(|it| self.string(it)),
            expiration: fields.get("expiration").and_then(integer),
            entries,
        })
    }
}

/// One cookie; every field is a PHP expression.
#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub cookie: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub value: Option<String>,
    pub expiration: Option<String>,
    pub hidden: Option<String>,
}

/// One cookie group; every field is a PHP expression.
#[derive(Clone, Debug)]
pub(super) struct Group {
    pub name: String,
    pub required: Option<String>,
    pub description: Option<String>,
    pub cookie: Option<String>,
    pub value: Option<String>,
    pub expiration: Option<String>,
    pub entries: Vec<Entry>,
}

/// The string-keyed items of an array literal. Shopware ignores the keys it
/// does not know, and so do the readers.
struct Fields(Vec<(String, SyntaxNode)>);

impl Fields {
    fn read(array: &SyntaxNode) -> Option<Self> {
        phpquery::array_items(array)
            .iter()
            .map(|item| {
                let key = phpquery::array_item_key(item).filter(|key| key.kind() == PHP_STRING)?;
                Some((
                    phpquery::string_value(&key),
                    phpquery::array_item_value(item)?,
                ))
            })
            .collect::<Option<Vec<_>>>()
            .map(Self)
    }

    fn get(&self, name: &str) -> Option<&SyntaxNode> {
        // The last of two equal keys wins.
        self.0
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    }
}

fn field(array: &SyntaxNode, name: &str) -> Option<SyntaxNode> {
    Fields::read(array)?.get(name).cloned()
}

pub(super) fn is_spread(item: &SyntaxNode) -> bool {
    item.child_token_of_kind(TK_ELLIPSIS).is_some()
}

/// The value of a method that takes nothing and only returns it.
pub(super) fn single_return(method: &SyntaxNode) -> Option<SyntaxNode> {
    let mut statements = method_statements(method)?.into_iter();
    let statement = statements.next()?;
    if statement.kind() != PHP_RETURN_STATEMENT || statements.next().is_some() {
        return None;
    }
    statement.children().next()
}

pub(super) fn method_statements(method: &SyntaxNode) -> Option<Vec<SyntaxNode>> {
    phpquery::direct_child(method, swlsp_parser_php::syntax::PHP_BLOCK)
        .map(|block| block.children().collect())
}

fn is_concatenation(node: &SyntaxNode) -> bool {
    node.kind() == PHP_BINARY_EXPRESSION && phpquery::expression_operator(node) == "."
}

fn cast(target: &str, node: &SyntaxNode) -> String {
    let text = trimmed_text(node);
    if is_member(node)
        || matches!(
            node.kind(),
            PHP_VARIABLE | PHP_MEMBER_CALL | PHP_FUNCTION_CALL | PHP_ARRAY_ACCESS
        )
    {
        format!("({target}) {text}")
    } else {
        format!("({target}) ({text})")
    }
}

/// `node` as an integer, converted the way PHP casts a literal.
fn integer(node: &SyntaxNode) -> Option<String> {
    let node = unwrap_parentheses(node);
    match node.kind() {
        PHP_NULL => None,
        PHP_STRING if !has_interpolation(&node) => {
            let value = phpquery::string_value(&node);
            let value = value.trim_start();
            let digits = value.bytes().take_while(u8::is_ascii_digit).count();
            // `-1` and `1e3` are too rare to convert by hand.
            if value.starts_with(['-', '+']) || value[digits..].starts_with(['.', 'e', 'E']) {
                return Some(cast("int", &node));
            }
            Some(value[..digits].parse::<u64>().unwrap_or(0).to_string())
        }
        PHP_NUMBER if compact(&node).bytes().all(|byte| byte.is_ascii_digit()) => {
            Some(compact(&node))
        }
        _ => Some(cast("int", &node)),
    }
}

fn has_interpolation(node: &SyntaxNode) -> bool {
    let text = compact(node);
    text.starts_with('"') && text.contains('$')
}

/// `node` as a boolean; `None` for the default `false`.
fn boolean(node: &SyntaxNode) -> Option<String> {
    let node = unwrap_parentheses(node);
    match node.kind() {
        PHP_NULL => None,
        PHP_BOOLEAN => eq_ignore_case(&compact(&node), "true").then(|| "true".to_owned()),
        _ => Some(cast("bool", &node)),
    }
}
