//! Lossless, composable JavaScript/TypeScript source rewrites on top of the
//! immutable JS CST.
//!
//! Mirrors [`swlsp_php_rewrite`]: a [`JsEditor`] collects related edits
//! (imports, destructured bindings, object properties, array elements, range
//! edits) against one immutable source snapshot and validates the complete set
//! with [`JsEditor::finish`].

use swlsp_parser_js::query as jsquery;
use swlsp_parser_js::syntax::{
    JS_ARRAY, JS_CALL_EXPRESSION, JS_IDENTIFIER, JS_IMPORT_STATEMENT, JS_MEMBER_EXPRESSION,
    JS_OBJECT, JS_STRING, JS_VARIABLE_DECLARATION, TK_COMMA, TK_IDENTIFIER, TK_OPEN_BRACE,
    TK_OPERATOR,
};
use swlsp_rewrite::{Builder, Edit, RewriteError, SyntaxRange, removal_range};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

/// A rejected or failed JS/TS rewrite.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Rewrite(#[from] RewriteError),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(message.into()))
}

/// Collects related JavaScript/TypeScript edits against one immutable snapshot.
pub struct JsEditor<'s> {
    source: &'s str,
    builder: Builder,
}

impl<'s> JsEditor<'s> {
    pub fn new(source: &'s str) -> Self {
        Self {
            source,
            builder: Builder::new(source),
        }
    }

    pub fn finish(&self) -> Result<Vec<Edit>> {
        Ok(self.builder.finish()?)
    }

    pub fn replace_range(&mut self, range: TextRange, text: impl Into<String>) -> Result<()> {
        Ok(self.builder.replace_range(range, text)?)
    }

    pub fn insert(&mut self, offset: u32, text: impl Into<String>) -> Result<()> {
        Ok(self.builder.insert(offset, text)?)
    }

    pub fn delete(&mut self, element: &impl SyntaxRange) -> Result<()> {
        Ok(self.builder.delete(element)?)
    }

    /// Removes a statement or import node together with its line and adjacent
    /// spacing via [`removal_range`].
    pub fn remove_statement(&mut self, node: &SyntaxNode) -> Result<()> {
        let range = removal_range(self.source, node.range_trimmed_trivia())?;
        Ok(self.builder.replace_range(range, "")?)
    }

    /// Replaces `import Binding from '...'` with `const Binding = <global>;`.
    pub fn replace_import_with_global(
        &mut self,
        import: &SyntaxNode,
        binding: &str,
        global: &str,
    ) -> Result<()> {
        if import.kind() != JS_IMPORT_STATEMENT {
            return invalid("replace JS import: node is not an import statement");
        }
        Ok(self.builder.replace_range(
            import.range_trimmed_trivia(),
            format!("const {binding} = {global};"),
        )?)
    }

    /// Removes `binding` from a destructuring variable declaration such as
    /// `const { Component } = Shopware;` or `const { A, Component } = Shopware;`.
    /// Removes the whole declaration line when `binding` is the only entry.
    /// Returns `Ok(true)` when a matching binding was removed.
    pub fn remove_destructured_binding(
        &mut self,
        declaration: &SyntaxNode,
        binding: &str,
    ) -> Result<bool> {
        if declaration.kind() != JS_VARIABLE_DECLARATION {
            return Ok(false);
        }
        let mut children = declaration.children();
        let Some(pattern) = children.next().filter(|node| node.kind() == JS_OBJECT) else {
            return Ok(false);
        };
        let bindings: Vec<SyntaxNode> = pattern.children().collect();
        let Some(index) = bindings
            .iter()
            .position(|entry| trimmed(self.source, entry) == binding)
        else {
            return Ok(false);
        };
        let range_of = |i: usize| bindings[i].range_trimmed_trivia();
        let remove = if bindings.len() == 1 {
            removal_range(self.source, declaration.range_trimmed_trivia())?
        } else if index + 1 < bindings.len() {
            TextRange::new(range_of(index).start(), range_of(index + 1).start())
        } else {
            TextRange::new(range_of(index - 1).end(), range_of(index).end())
        };
        self.builder.replace_range(remove, "")?;
        Ok(true)
    }

    /// Appends `element` (e.g. `"'my-event'"`) to a JS array literal.
    pub fn append_array_element(&mut self, array: &SyntaxNode, element: &str) -> Result<()> {
        if array.kind() != JS_ARRAY {
            return invalid("append JS array element: node is not an array");
        }
        let element = element.trim();
        if element.is_empty() {
            return invalid("append JS array element: element is empty");
        }
        let trimmed_range = array.range_trimmed_trivia();
        let close = u32::from(trimmed_range.end())
            .checked_sub(1)
            .ok_or_else(|| Error::Invalid("append JS array element: empty array node".into()))?;
        let multiline = self
            .source
            .get(usize::from(trimmed_range.start())..usize::from(trimmed_range.end()))
            .is_some_and(|text| text.contains('\n'));
        match array.children().last() {
            None => self.insert(close, element),
            Some(last) if !multiline => {
                let last_end = u32::from(last.range_trimmed_trivia().end());
                let between = self
                    .source
                    .get(last_end as usize..close as usize)
                    .unwrap_or("");
                if between.contains(',') {
                    self.insert(close, format!(" {element}"))
                } else {
                    self.insert(last_end, format!(", {element}"))
                }
            }
            Some(last) => {
                let last_range = last.range_trimmed_trivia();
                let item_indent = line_indent(self.source, &last);
                let last_end = u32::from(last_range.end());
                let between = self
                    .source
                    .get(last_end as usize..close as usize)
                    .unwrap_or("");
                if between.contains(',') {
                    let close_line_start = line_start(self.source, close);
                    self.insert(close_line_start, format!("{item_indent}{element},\n"))
                } else {
                    self.insert(last_end, format!(",\n{item_indent}{element}"))
                }
            }
        }
    }

    /// Inserts `property_text` (e.g. `"emits: ['update']"`) into a JS object
    /// literal, placing it after the last existing property listed in
    /// `after_keys` (or before the first property when none of `after_keys`
    /// are present).
    pub fn insert_object_property(
        &mut self,
        object: &SyntaxNode,
        property_text: &str,
        after_keys: &[&str],
    ) -> Result<()> {
        if object.kind() != JS_OBJECT {
            return invalid("insert JS object property: node is not an object");
        }
        let property_text = property_text.trim();
        if property_text.is_empty() {
            return invalid("insert JS object property: property is empty");
        }
        let properties = jsquery::properties(object);
        let Some(first) = properties.first() else {
            let trimmed_range = object.range_trimmed_trivia();
            let close = u32::from(trimmed_range.end()).saturating_sub(1);
            let obj_indent = line_indent(self.source, object);
            return self.insert(
                close,
                format!("\n{obj_indent}    {property_text},\n{obj_indent}"),
            );
        };
        let indent = line_indent(self.source, first);
        let after = properties.iter().rev().find(|property| {
            jsquery::property_name(property).is_some_and(|name| after_keys.contains(&name.as_str()))
        });
        match after {
            Some(property) => {
                let comma = property
                    .siblings_with_tokens(swlsp_syntax::rowan::Direction::Next)
                    .skip(1)
                    .find(|element| !element.kind().is_trivia())
                    .filter(|element| element.kind() == TK_COMMA);
                match comma {
                    Some(comma) => self.insert(
                        u32::from(comma.text_range().end()),
                        format!("\n\n{indent}{property_text},"),
                    ),
                    None => self.insert(
                        u32::from(property.range_trimmed_trivia().end()),
                        format!(",\n\n{indent}{property_text}"),
                    ),
                }
            }
            None => self.insert(
                u32::from(first.range_trimmed_trivia().start()),
                format!("{property_text},\n\n{indent}"),
            ),
        }
    }
}

// ---------------------------------------------------------------------------
// Shared JS CST query helpers for rules and fixes

/// The module specifier string of an `import ... from '...'` statement.
pub fn import_source(import: &SyntaxNode) -> Option<String> {
    let source = import.children().find(|child| child.kind() == JS_STRING)?;
    Some(jsquery::string_value(&source))
}

/// The bound identifier of `import Name from '...'`; `None` for named,
/// namespace, or side-effect imports.
pub fn default_import_binding(import: &SyntaxNode) -> Option<String> {
    let mut tokens = import
        .children_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .skip(1);
    let first = tokens.next()?;
    let second = tokens.next()?;
    (first.kind() == TK_IDENTIFIER && second.text() == "from" && first.kind() != TK_OPEN_BRACE)
        .then(|| first.text().to_owned())
}

/// The path of a side-effect `import './file'` without bindings.
pub fn side_effect_import(import: &SyntaxNode) -> Option<String> {
    let binds = import
        .children_with_tokens()
        .filter_map(|element| element.into_token())
        .any(|token| [TK_IDENTIFIER, TK_OPEN_BRACE, TK_OPERATOR].contains(&token.kind()));
    if binds {
        return None;
    }
    import_source(import)
}

/// Count of `TK_IDENTIFIER` tokens named `name` anywhere under `root`.
pub fn identifier_mentions(root: &SyntaxNode, name: &str) -> usize {
    root.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == TK_IDENTIFIER && token.text() == name)
        .count()
}

/// Whether `binding` appears only once in `root` (its own declaration/import).
pub fn is_binding_unused(root: &SyntaxNode, binding: &str) -> bool {
    identifier_mentions(root, binding) == 1
}

/// Calls of the form `binding.method(...)` in `root`, paired with `method`.
pub fn member_calls_on_binding(root: &SyntaxNode, binding: &str) -> Vec<(SyntaxNode, String)> {
    jsquery::nodes(root, &[JS_CALL_EXPRESSION])
        .into_iter()
        .filter_map(|call| {
            let callee = jsquery::call_callee(&call)?;
            if callee.kind() != JS_MEMBER_EXPRESSION {
                return None;
            }
            let mut parts = callee.children();
            let (object, method) = (parts.next()?, parts.next()?);
            (object.kind() == JS_IDENTIFIER
                && object.text().to_string().trim() == binding
                && method.kind() == JS_IDENTIFIER
                && parts.next().is_none())
            .then(|| (call, method.text().to_string().trim().to_owned()))
        })
        .collect()
}

/// The single expression node inside a JS argument when it contains no
/// top-level operators (`a || b`).
pub fn single_expression(argument: &SyntaxNode) -> Option<SyntaxNode> {
    let mut children = argument.children();
    let expression = children.next()?;
    let same = expression.text().to_string().trim() == argument.text().to_string().trim();
    (children.next().is_none() && same).then_some(expression)
}

/// Formats `argument` so `.method()` can be chained on it safely, adding
/// parentheses around compound expressions.
pub fn receiver_text(argument: &SyntaxNode) -> String {
    let text = argument.text().to_string().trim().to_owned();
    match single_expression(argument).map(|expression| expression.kind()) {
        Some(JS_IDENTIFIER | JS_MEMBER_EXPRESSION | JS_CALL_EXPRESSION) => text,
        _ => format!("({text})"),
    }
}

/// Horizontal whitespace at the start of the line containing `node`.
pub fn line_indent<'s>(source: &'s str, node: &SyntaxNode) -> &'s str {
    let start = u32::from(node.range_trimmed_trivia().start());
    let line = line_start(source, start) as usize;
    let bytes = source.as_bytes();
    let mut end = line;
    while end < bytes.len() && matches!(bytes[end], b' ' | b'\t') {
        end += 1;
    }
    &source[line..end]
}

fn trimmed<'s>(source: &'s str, node: &SyntaxNode) -> &'s str {
    let range = node.range_trimmed_trivia();
    source
        .get(usize::from(range.start())..usize::from(range.end()))
        .unwrap_or("")
}

fn line_start(source: &str, offset: u32) -> u32 {
    let offset = (offset as usize).min(source.len());
    source.as_bytes()[..offset]
        .iter()
        .rposition(|&byte| byte == b'\n')
        .map_or(0, |index| index as u32 + 1)
}

/// Helper for building a `TextRange` from `u32` offsets.
pub fn text_range(start: u32, end: u32) -> TextRange {
    TextRange::new(TextSize::from(start), TextSize::from(end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use swlsp_parser_js::parse;
    use swlsp_rewrite::apply;

    #[test]
    fn append_array_element_handles_empty_single_and_multiline() {
        for (source, expected) in [
            ("const a = [];", "const a = ['save'];"),
            ("const a = ['open'];", "const a = ['open', 'save'];"),
            ("const a = ['open',];", "const a = ['open', 'save'];"),
            (
                "const a = [\n    'open',\n];",
                "const a = [\n    'open',\n    'save',\n];",
            ),
        ] {
            let parsed = parse(source);
            let array = jsquery::nodes(&parsed.tree.root(), &[JS_ARRAY])[0].clone();
            let mut editor = JsEditor::new(source);
            editor.append_array_element(&array, "'save'").unwrap();
            assert_eq!(apply(source, &editor.finish().unwrap()).unwrap(), expected);
        }
    }

    #[test]
    fn insert_object_property_respects_order_and_indentation() {
        let source = "export default {\n    name: 'my-comp',\n\n    methods: {},\n};\n";
        let parsed = parse(source);
        let obj = jsquery::nodes(&parsed.tree.root(), &[JS_OBJECT])[0].clone();
        let mut editor = JsEditor::new(source);
        editor
            .insert_object_property(&obj, "emits: ['saved']", &["name", "template"])
            .unwrap();
        assert_eq!(
            apply(source, &editor.finish().unwrap()).unwrap(),
            "export default {\n    name: 'my-comp',\n\n    emits: ['saved'],\n\n    methods: {},\n};\n"
        );
    }

    #[test]
    fn remove_destructured_binding_handles_single_and_multiple_bindings() {
        for (source, expected) in [
            (
                "const { Component } = Shopware;\nexport default {};\n",
                "export default {};\n",
            ),
            (
                "const { Component, Mixin } = Shopware;\n",
                "const { Mixin } = Shopware;\n",
            ),
            (
                "const { Mixin, Component } = Shopware;\n",
                "const { Mixin } = Shopware;\n",
            ),
        ] {
            let parsed = parse(source);
            let decl = jsquery::nodes(&parsed.tree.root(), &[JS_VARIABLE_DECLARATION])[0].clone();
            let mut editor = JsEditor::new(source);
            assert!(
                editor
                    .remove_destructured_binding(&decl, "Component")
                    .unwrap()
            );
            assert_eq!(apply(source, &editor.finish().unwrap()).unwrap(), expected);
        }
    }

    #[test]
    fn import_and_call_helpers_match_default_imports_and_calls() {
        let source = "import DomAccess from 'src/helper/dom-access.helper';\nDomAccess.querySelector(a || b, '.x');\n";
        let parsed = parse(source);
        let root = parsed.tree.root();
        let import = jsquery::nodes(&root, &[JS_IMPORT_STATEMENT])[0].clone();
        assert_eq!(
            import_source(&import).as_deref(),
            Some("src/helper/dom-access.helper")
        );
        assert_eq!(
            default_import_binding(&import).as_deref(),
            Some("DomAccess")
        );
        assert!(!is_binding_unused(&root, "DomAccess"));

        let calls = member_calls_on_binding(&root, "DomAccess");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].1, "querySelector");
        let arg0 = jsquery::argument(&calls[0].0, 0).unwrap();
        assert_eq!(receiver_text(&arg0), "(a || b)");
    }
}
