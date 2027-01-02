//! Template refs: the elements a component reaches through `this.$refs`.

use swlsp_parser_twig::ast::AstNode;

use crate::*;

/// One `ref="name"` attribute of a template.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VueTemplateRef {
    pub name: String,
    /// The tag carrying the attribute.
    pub tag: String,
    /// Whether the tag is rendered by a `v-for`, which makes `$refs.name` an
    /// array.
    pub repeated: bool,
    /// 1-based declaration line.
    pub line: u32,
    /// Exact UTF-16 range of the name in `file_path`.
    pub name_range: AdminSourceRange,
    pub file_path: String,
}

/// A member access below `$refs`, as in `this.$refs.grid.reload`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefAccess {
    /// `$refs.name`; empty for an incomplete `$refs.`.
    Ref(String),
    /// `$refs.name.member`; the member is empty while it is incomplete.
    Member(String, String),
}

impl RefAccess {
    fn new(mut receiver: Vec<String>, name: String) -> Option<Self> {
        match receiver.len() {
            0 => Some(Self::Ref(name)),
            1 => Some(Self::Member(receiver.remove(0), name)),
            _ => None,
        }
    }
}

/// The access through `this.$refs` at a JavaScript node.
pub fn javascript_ref_access(node: &SyntaxNode) -> Option<RefAccess> {
    let (receiver, name) = javascript_static_member(node, "this.$refs")?;
    RefAccess::new(receiver, name)
}

/// The access through `$refs` at `offset` in a template expression.
pub fn twig_ref_access(root: &SyntaxNode, content: &str, offset: u32) -> Option<RefAccess> {
    let access = twig_vue_expression_member_at_offset(root, content, offset)?;
    if access.root != "$refs"
        || access.root_called
        || access
            .receiver
            .iter()
            .any(|segment| segment.called || segment.indexed)
    {
        return None;
    }
    RefAccess::new(
        access
            .receiver
            .into_iter()
            .map(|segment| segment.name)
            .collect(),
        access.member,
    )
}

/// The event name string of an `$emit` call at a JavaScript node.
pub fn javascript_emitted_event_at(node: &SyntaxNode) -> Option<SyntaxNode> {
    jsquery::string_in_call(node, 0, &["this.$emit", "$emit", "emit", "context.emit"])
        .then(|| jsquery::string_at(node))
        .flatten()
}

/// The member name string of a `this.$super` call at a JavaScript node.
pub fn javascript_super_member_at(node: &SyntaxNode) -> Option<SyntaxNode> {
    jsquery::string_in_call(node, 0, &["this.$super"])
        .then(|| jsquery::string_at(node))
        .flatten()
}

/// The member name in the argument of a `this.$super` call.
pub fn super_member_name(written: &str) -> &str {
    written
        .strip_suffix(".get")
        .or_else(|| written.strip_suffix(".set"))
        .unwrap_or(written)
}

/// The event name at `offset` in an `$emit('name')` call of a template
/// expression, with its range.
pub fn twig_emitted_event_at(
    node: &SyntaxNode,
    content: &str,
    offset: u32,
) -> Option<(String, TextRange)> {
    if !is_twig_vue_expression_at(node, offset) {
        return None;
    }
    let is_name =
        |character: &char| character.is_ascii_alphanumeric() || "_-:.".contains(*character);
    let (before, after) = content.split_at_checked(offset as usize)?;
    let start = before.len() - before.chars().rev().take_while(is_name).count();
    let end = before.len() + after.chars().take_while(is_name).count();
    before[..start]
        .strip_suffix(['\'', '"', '`'])?
        .trim_end()
        .strip_suffix('(')?
        .trim_end()
        .strip_suffix("$emit")?;
    let range = TextRange::new(
        TextSize::from(u32::try_from(start).ok()?),
        TextSize::from(u32::try_from(end).ok()?),
    );
    Some((content[start..end].to_owned(), range))
}

/// The refs a template declares, in source order.
pub fn parse_template_refs(root: &SyntaxNode, line_index: &LineIndex) -> Vec<VueTemplateRef> {
    twigquery::iterate_nodes(root, &[twigsyntax::HTML_STARTING_TAG])
        .filter_map(twigast::HtmlStartingTag::cast)
        .filter_map(|tag| {
            let attribute = tag.attributes().find(|attribute| {
                twigquery::html_attribute_name(attribute.syntax()).as_deref() == Some("ref")
            })?;
            let (name, range) = static_html_attribute_value_range(&attribute)?;
            if name.is_empty() || name.contains("{{") {
                return None;
            }
            let (line, name_range) =
                utf16_source_range(line_index, u32::from(range.start()), u32::from(range.end()));
            Some(VueTemplateRef {
                name,
                tag: tag.name()?.text().to_owned(),
                repeated: is_repeated(&tag),
                line: line + 1,
                name_range,
                file_path: String::new(),
            })
        })
        .collect()
}

fn is_repeated(tag: &twigast::HtmlStartingTag) -> bool {
    tag.syntax()
        .ancestors()
        .filter_map(twigast::HtmlTag::cast)
        .flat_map(|element| element.attributes())
        .any(|attribute| {
            twigquery::html_attribute_name(attribute.syntax()).as_deref() == Some("v-for")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_template_refs() {
        let refs = parse_template_content(
            r#"{% block a %}<sw-grid ref="grid" /><div v-for="x in y"><input ref="field-x"></div>
<p :ref="dynamic" ref=""></p>{% endblock %}"#,
        )
        .template_refs;
        let found: Vec<_> = refs
            .iter()
            .map(|found| {
                (
                    found.name.as_str(),
                    found.tag.as_str(),
                    found.repeated,
                    found.line,
                    found.name_range.start_character,
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                ("grid", "sw-grid", false, 1, 27),
                ("field-x", "input", true, 1, 67),
            ]
        );
    }

    #[test]
    fn reads_ref_access() {
        let access = |source: &str| {
            let offset = source.find('|').unwrap();
            let source = source.replacen('|', "", 1);
            let node = swlsp_parser_js::parse(&source)
                .root()
                .node_at(TextSize::from(offset as u32 - 1))
                .unwrap();
            javascript_ref_access(&node)
        };
        let reference = |name: &str| Some(RefAccess::Ref(name.into()));
        let member = |name: &str, member: &str| Some(RefAccess::Member(name.into(), member.into()));
        for (source, expected) in [
            ("this.$refs.|;", reference("")),
            ("this.$refs.gr|id;", reference("grid")),
            ("this.$refs.gr|id.reload();", reference("grid")),
            ("this.$refs?.gr|id?.reload();", reference("grid")),
            ("this.$refs.grid.|;", member("grid", "")),
            ("this.$refs.grid?.rel|oad();", member("grid", "reload")),
            ("this.$refs.grid.items.len|gth;", None),
            ("this.$ref|s.grid;", None),
            ("this.refs.gr|id;", None),
        ] {
            assert_eq!(access(source), expected, "{source}");
        }
    }
}
