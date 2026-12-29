//! Completions of Vue directives in Administration markup: Vue's own and the
//! registered ones.

use std::collections::HashSet;

use swlsp_admin::{VUE_BUILTIN_DIRECTIVES, VueBuiltinDirective, is_component_tag};
use swlsp_lsp::CompletionRequest;
use swlsp_lsp_protocol as protocol;
use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax::HTML_ATTRIBUTE;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt as _, TextRange, TextSize};

use super::AdminCompletionProvider;
use super::components::{item, set_markdown};
use super::scope::admin_completion_offset;
use crate::completion::common::{protocol_range, text_edit};

impl AdminCompletionProvider {
    /// Directives for the attribute name at the cursor. They replace the whole
    /// name, so that `v-i|` does not become `v-v-if`.
    pub(super) fn markup_directive_completions(
        &self,
        request: &CompletionRequest,
        template_path: &str,
    ) -> Vec<protocol::CompletionItem> {
        let custom = self.get_directive_completions(true, template_path);
        let (Some(node), Some(offset), Some(line_index)) = (
            request.node.as_ref(),
            admin_completion_offset(request),
            request.line_index(),
        ) else {
            return custom;
        };
        let Some(start_tag) = twigquery::starting_html_tag_at(node) else {
            return custom;
        };
        let Some(name) = attribute_name_at(request.source(), offset) else {
            return Vec::new();
        };
        if is_in_attribute_value(node, offset) {
            return Vec::new();
        }
        let edit_range = protocol_range(name.range, line_index);
        let tag = TagAttributes::new(&start_tag, name.range);
        let mut items = Vec::with_capacity(VUE_BUILTIN_DIRECTIVES.len() + custom.len());
        for (position, directive) in VUE_BUILTIN_DIRECTIVES.iter().enumerate() {
            if !tag.accepts(directive.name) {
                continue;
            }
            let label = format!("v-{}", directive.name);
            let mut completion = item(
                &label,
                protocol::CompletionItemKind::KEYWORD,
                "Vue directive",
            );
            set_markdown(&mut completion, directive.markdown());
            // Vue's own directives come first, in order of use.
            completion.sort_text = format!("v-!{position:02}");
            let mut text = label;
            if !name.has_value && !directive.value.is_empty() {
                text = directive_snippet(directive, &tag);
                completion.insert_text_format = Some(protocol::InsertTextFormat::SNIPPET);
            }
            completion.text_edit = Some(text_edit(edit_range, text));
            items.push(completion);
        }
        items.extend(custom.into_iter().map(|mut completion| {
            completion.text_edit = Some(text_edit(edit_range, completion.label.clone()));
            completion
        }));
        items
    }
}

fn directive_snippet(directive: &VueBuiltinDirective, tag: &TagAttributes) -> String {
    let mut text = format!("v-{}=\"{}\"", directive.name, directive.value);
    if directive.name == "for" && !tag.has_key() {
        text += " :key=\"${3:$1.id}\"";
    }
    text
}

struct AttributeName {
    range: TextRange,
    has_value: bool,
}

/// The possibly empty attribute name around `offset`; `None` once it carries an
/// argument, a modifier or a shorthand, where no directive name can follow.
fn attribute_name_at(content: &str, offset: u32) -> Option<AttributeName> {
    let (before, after) = content.split_at_checked(offset as usize)?;
    let is_name = |character: &char| character.is_ascii_alphanumeric() || *character == '-';
    let start = before.len() - before.chars().rev().take_while(is_name).count();
    if !before[..start].ends_with(|character: char| character.is_whitespace()) {
        return None;
    }
    let end = before.len() + after.chars().take_while(is_name).count();
    Some(AttributeName {
        range: TextRange::new(
            TextSize::from(u32::try_from(start).ok()?),
            TextSize::from(u32::try_from(end).ok()?),
        ),
        has_value: content[end..].starts_with(['=', ':', '.']),
    })
}

fn is_in_attribute_value(node: &SyntaxNode, offset: u32) -> bool {
    twigquery::html_attribute_at(node).is_some_and(|attribute| {
        let start = u32::from(attribute.text_range().start());
        let length = offset.saturating_sub(start) as usize;
        attribute
            .text_string()
            .get(..length)
            .is_some_and(|typed| typed.contains('='))
            && offset < u32::from(attribute.text_range().end())
    })
}

/// The other attributes of the tag being edited.
struct TagAttributes {
    tag: String,
    names: HashSet<String>,
}

impl TagAttributes {
    fn new(start_tag: &SyntaxNode, edited: TextRange) -> Self {
        let names = twigquery::iterate_nodes(start_tag, &[HTML_ATTRIBUTE])
            .filter(|attribute| !attribute.text_range().contains_range(edited))
            .filter_map(|attribute| twigquery::html_attribute_name(&attribute))
            .collect();
        Self {
            tag: twigquery::html_tag_name(start_tag).unwrap_or_default(),
            names,
        }
    }

    fn has_key(&self) -> bool {
        [":key", "v-bind:key", "key"]
            .iter()
            .any(|name| self.names.contains(*name))
    }

    /// Whether the directive can be added.
    fn accepts(&self, directive: &str) -> bool {
        let has = |name: &str| self.names.contains(&format!("v-{name}"));
        match directive {
            "if" | "else-if" | "else" => !["if", "else-if", "else"].into_iter().any(has),
            "model" => {
                !has("model")
                    && (is_component_tag(&self.tag)
                        || matches!(
                            self.tag.as_str(),
                            "input" | "select" | "textarea" | "component"
                        ))
            }
            "slot" => !has("slot") && (self.tag == "template" || is_component_tag(&self.tag)),
            _ => !has(directive),
        }
    }
}
