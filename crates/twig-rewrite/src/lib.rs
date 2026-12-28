//! Lossless, composable Twig & HTML source rewrites on top of the immutable
//! Twig CST.
//!
//! Mirrors [`swlsp_php_rewrite`] and [`swlsp_js_rewrite`]: a [`TwigEditor`]
//! collects structured HTML tag, attribute, and Twig filter edits against one
//! immutable snapshot and validates them with [`TwigEditor::finish`].

use swlsp_parser_twig::ast::{AstNode, HtmlTag};
use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax::{
    HTML_ATTRIBUTE, HTML_ATTRIBUTE_LIST, HTML_STARTING_TAG, HTML_STRING_INNER, HTML_TAG,
    TK_SINGLE_PIPE, TWIG_FILTER,
};
use swlsp_rewrite::{Builder, Edit, RewriteError, SyntaxRange};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};
use swlsp_textutil::{eq_ignore_case, lowercase};

/// A rejected or failed Twig/HTML rewrite.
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

/// Collects related Twig/HTML edits against one immutable source snapshot.
pub struct TwigEditor<'s> {
    source: &'s str,
    builder: Builder,
}

impl<'s> TwigEditor<'s> {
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

    /// Renames an `HTML_TAG`'s opening tag and matching closing tag (if any).
    pub fn rename_html_tag(&mut self, html_tag: &SyntaxNode, new_name: &str) -> Result<()> {
        let new_name = new_name.trim();
        if new_name.is_empty() {
            return invalid("rename HTML tag: new name is empty");
        }
        let Some(tag) = (html_tag.kind() == HTML_TAG)
            .then(|| HtmlTag::cast(html_tag.clone()))
            .flatten()
        else {
            return invalid("rename HTML tag: node is not an HTML tag");
        };
        let Some(opening) = tag.starting_tag().and_then(|start| start.name()) else {
            return invalid("rename HTML tag: opening tag name is unavailable");
        };
        let old_name = opening.text().to_owned();
        self.builder.replace_range(opening.text_range(), new_name)?;
        if let Some(closing) = tag.ending_tag().and_then(|end| end.name())
            && closing.text() == old_name
        {
            self.builder.replace_range(closing.text_range(), new_name)?;
        }
        Ok(())
    }

    /// Inserts `prefix` (such as `":"` or `"@"`) immediately before an
    /// `HTML_ATTRIBUTE` name.
    pub fn prefix_html_attribute(&mut self, attribute: &SyntaxNode, prefix: &str) -> Result<()> {
        if attribute.kind() != HTML_ATTRIBUTE {
            return invalid("prefix HTML attribute: node is not an HTML attribute");
        }
        self.insert(u32::from(attribute.range_trimmed_trivia().start()), prefix)
    }

    /// Inserts `attribute_text` (e.g. `type="button"` or `alt=""`) right before
    /// the closing `>` or `/>` of an `HTML_STARTING_TAG`.
    pub fn add_html_attribute(
        &mut self,
        start_tag: &SyntaxNode,
        attribute_text: &str,
    ) -> Result<()> {
        if start_tag.kind() != HTML_STARTING_TAG {
            return invalid("add HTML attribute: node is not a starting tag");
        }
        let attribute_text = attribute_text.trim();
        if attribute_text.is_empty() {
            return invalid("add HTML attribute: attribute text is empty");
        }
        let range = start_tag.range_trimmed_trivia();
        let text = self
            .source
            .get(usize::from(range.start())..usize::from(range.end()))
            .unwrap_or("");
        let (close_len, self_closing) = if text.ends_with("/>") {
            (2u32, true)
        } else if text.ends_with('>') {
            (1u32, false)
        } else {
            return invalid("add HTML attribute: closing delimiter not found");
        };
        let mut insert_at = u32::from(range.end()) - close_len;
        if self_closing {
            // Keep any space before `/>` after the new attribute: `<img />` -> `<img alt="" />`.
            while insert_at > u32::from(range.start())
                && matches!(self.source.as_bytes()[insert_at as usize - 1], b' ' | b'\t')
            {
                insert_at -= 1;
            }
        }
        self.insert(insert_at, format!(" {attribute_text}"))
    }

    /// Ensures `start_tag` carries space-separated token `token_value` in
    /// attribute `attr_name` (e.g. `rel="noopener"`): adds the attribute if
    /// missing, or appends ` token_value` inside an existing static quoted
    /// attribute value if not already present.
    pub fn set_or_append_html_attribute(
        &mut self,
        start_tag: &SyntaxNode,
        attr_name: &str,
        token_value: &str,
    ) -> Result<()> {
        if start_tag.kind() != HTML_STARTING_TAG {
            return invalid("set HTML attribute token: node is not a starting tag");
        }
        let existing = start_tag
            .children()
            .find(|child| child.kind() == HTML_ATTRIBUTE_LIST)
            .into_iter()
            .flat_map(|list| list.children())
            .filter(|child| child.kind() == HTML_ATTRIBUTE)
            .find(|attr| {
                twigquery::html_attribute_name(attr)
                    .is_some_and(|name| eq_ignore_case(&name, attr_name))
            });
        let Some(existing) = existing else {
            return self.add_html_attribute(start_tag, &format!("{attr_name}=\"{token_value}\""));
        };
        let Some(inner) = existing
            .descendants()
            .find(|node| node.kind() == HTML_STRING_INNER)
        else {
            // Boolean attribute without a value: replace with `attr="token"`.
            return self.replace_range(
                existing.range_trimmed_trivia(),
                format!("{attr_name}=\"{token_value}\""),
            );
        };
        if inner.children().next().is_some() {
            return invalid("set HTML attribute token: attribute value contains Twig");
        }
        let current = inner.text().to_string();
        if lowercase(&current)
            .split_whitespace()
            .any(|token| token == lowercase(token_value))
        {
            return Ok(());
        }
        let end = u32::from(inner.text_range().end());
        if current.trim().is_empty() {
            self.replace_range(inner.text_range(), token_value)
        } else {
            self.insert(end, format!(" {token_value}"))
        }
    }

    /// Removes an `HTML_ATTRIBUTE` along with its immediately preceding
    /// horizontal whitespace so neighboring attributes stay cleanly spaced.
    pub fn remove_html_attribute(&mut self, attribute: &SyntaxNode) -> Result<()> {
        if attribute.kind() != HTML_ATTRIBUTE {
            return invalid("remove HTML attribute: node is not an HTML attribute");
        }
        let trimmed = attribute.range_trimmed_trivia();
        let mut start = usize::from(trimmed.start());
        let bytes = self.source.as_bytes();
        while start > 0 && matches!(bytes[start - 1], b' ' | b'\t') {
            start -= 1;
        }
        self.replace_range(
            TextRange::new(TextSize::from(start as u32), trimmed.end()),
            "",
        )
    }

    /// Replaces the filter name of a `TWIG_FILTER` node (e.g. `|raw` -> `|sw_sanitize`).
    pub fn replace_twig_filter(
        &mut self,
        filter_node: &SyntaxNode,
        new_filter: &str,
    ) -> Result<()> {
        if filter_node.kind() != TWIG_FILTER {
            return invalid("replace Twig filter: node is not a Twig filter");
        }
        let new_filter = new_filter.trim();
        if new_filter.is_empty() {
            return invalid("replace Twig filter: new filter name is empty");
        }
        let Some(target) = filter_node.children().last() else {
            return invalid("replace Twig filter: filter name operand is unavailable");
        };
        self.replace_range(target.range_trimmed_trivia(), new_filter)
    }

    /// Removes a `TWIG_FILTER` application (the `|` token and filter name/args)
    /// while keeping its input operand intact: `{{ x|raw }}` -> `{{ x }}`.
    pub fn remove_twig_filter(&mut self, filter_node: &SyntaxNode) -> Result<()> {
        if filter_node.kind() != TWIG_FILTER {
            return invalid("remove Twig filter: node is not a Twig filter");
        }
        let Some(pipe) = filter_node.child_token_of_kind(TK_SINGLE_PIPE) else {
            return invalid("remove Twig filter: pipe token not found");
        };
        let end = filter_node.range_trimmed_trivia().end();
        let mut start = usize::from(pipe.text_range().start());
        let bytes = self.source.as_bytes();
        // Trim spaces between the operand and `|` only when the operand sits on the same line.
        while start > 0 && matches!(bytes[start - 1], b' ' | b'\t') {
            start -= 1;
        }
        self.replace_range(TextRange::new(TextSize::from(start as u32), end), "")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swlsp_parser_twig::parse;
    use swlsp_rewrite::apply;

    #[test]
    fn rename_html_tag_updates_opening_and_closing_tags() {
        let source = "<sw-button variant=\"primary\">Save</sw-button>";
        let parsed = parse(source);
        let tag = twigquery::nodes(&parsed.tree.root(), &[HTML_TAG])[0].clone();
        let mut editor = TwigEditor::new(source);
        editor.rename_html_tag(&tag, "mt-button").unwrap();
        assert_eq!(
            apply(source, &editor.finish().unwrap()).unwrap(),
            "<mt-button variant=\"primary\">Save</mt-button>"
        );
    }

    #[test]
    fn add_and_append_html_attributes_preserve_delimiters() {
        let source = "<button>Go</button><img src=\"a.png\" /><a href=\"/\" target=\"_blank\" rel=\"external\">x</a>";
        let parsed = parse(source);
        let starts = twigquery::nodes(&parsed.tree.root(), &[HTML_STARTING_TAG]);
        let mut editor = TwigEditor::new(source);
        editor
            .add_html_attribute(&starts[0], "type=\"button\"")
            .unwrap();
        editor.add_html_attribute(&starts[1], "alt=\"\"").unwrap();
        editor
            .set_or_append_html_attribute(&starts[2], "rel", "noopener")
            .unwrap();
        assert_eq!(
            apply(source, &editor.finish().unwrap()).unwrap(),
            "<button type=\"button\">Go</button><img src=\"a.png\" alt=\"\" /><a href=\"/\" target=\"_blank\" rel=\"external noopener\">x</a>"
        );
    }

    #[test]
    fn prefix_and_remove_html_attributes() {
        let source = "<sw-input disabled class=\"a\" class=\"b\" />";
        let parsed = parse(source);
        let attrs = twigquery::nodes(&parsed.tree.root(), &[HTML_ATTRIBUTE]);
        let mut editor = TwigEditor::new(source);
        editor.prefix_html_attribute(&attrs[0], ":").unwrap();
        editor.remove_html_attribute(&attrs[2]).unwrap();
        assert_eq!(
            apply(source, &editor.finish().unwrap()).unwrap(),
            "<sw-input :disabled class=\"a\" />"
        );
    }

    #[test]
    fn replace_and_remove_twig_filters() {
        let source = "{{ 'a'|trans|raw }} <div title=\"{{ x | raw }}\"></div>";
        let parsed = parse(source);
        let filters = twigquery::nodes(&parsed.tree.root(), &[TWIG_FILTER]);
        let raw_filters: Vec<SyntaxNode> = filters
            .into_iter()
            .filter(|node| twigquery::filter_name(node).as_deref() == Some("raw"))
            .collect();
        let mut editor = TwigEditor::new(source);
        editor
            .replace_twig_filter(&raw_filters[0], "sw_sanitize")
            .unwrap();
        editor.remove_twig_filter(&raw_filters[1]).unwrap();
        assert_eq!(
            apply(source, &editor.finish().unwrap()).unwrap(),
            "{{ 'a'|trans|sw_sanitize }} <div title=\"{{ x }}\"></div>"
        );
    }
}
