//! Slot name completions for Administration components.

use std::collections::{HashMap, HashSet};

use swlsp_admin::{VueComponent, VueComponentSlot};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax as twigsyntax;
use swlsp_syntax::SyntaxNode;

use super::AdminCompletionProvider;
use super::components::{item, set_markdown};

impl AdminCompletionProvider {
    /// Slot names of `component_name`.
    #[cfg(test)]
    pub(super) fn get_slot_completions(
        &self,
        component_name: &str,
        node: Option<&SyntaxNode>,
        template_path: &str,
    ) -> Vec<protocol::CompletionItem> {
        let Some(index) = self.index.as_ref() else {
            return Vec::new();
        };
        match index.get_component_for_template_tag_shared(template_path, component_name, None) {
            Ok(Some(component)) => {
                self.get_slot_completions_for_components(&[VueComponent::clone(&component)], node)
            }
            _ => Vec::new(),
        }
    }

    pub(super) fn get_slot_completions_for_components(
        &self,
        components: &[VueComponent],
        node: Option<&SyntaxNode>,
    ) -> Vec<protocol::CompletionItem> {
        if components.is_empty() {
            return Vec::new();
        }
        // Inside a complete tag only the name is missing. A lone `#` leaves the
        // closing `/>` in an error node of the tag.
        let tag_is_closed = node
            .and_then(twigquery::starting_html_tag_at)
            .is_some_and(|tag| {
                tag.descendants_with_tokens().any(|child| {
                    matches!(
                        child.kind(),
                        twigsyntax::TK_GREATER_THAN | twigsyntax::TK_SLASH_GREATER_THAN
                    )
                })
            });

        let mut counts: HashMap<&str, usize> = HashMap::new();
        let mut slots: HashMap<&str, &VueComponentSlot> = HashMap::new();
        for component in components {
            let mut seen = HashSet::new();
            for slot in &component.slots {
                if slot.is_dynamic_name() || slot.name.is_empty() || !seen.insert(&slot.name) {
                    continue;
                }
                *counts.entry(&slot.name).or_default() += 1;
                slots.insert(&slot.name, slot);
            }
        }
        let mut names: Vec<&str> = slots
            .keys()
            .copied()
            .filter(|name| counts[name] == components.len())
            .collect();
        names.sort_unstable();
        let mut component_names: Vec<&str> = components
            .iter()
            .map(|component| component.name.as_str())
            .collect();
        component_names.sort_unstable();

        let mut items = Vec::with_capacity(names.len());
        for name in names {
            let slot = slots[name];
            let detail = if components.len() > 1 {
                "slot • all dynamic candidates"
            } else {
                "slot"
            };
            let mut completion = item(&slot.name, protocol::CompletionItemKind::PROPERTY, detail);
            if tag_is_closed {
                completion.insert_text = slot.name.clone();
                completion.insert_text_format = Some(protocol::InsertTextFormat::PLAIN_TEXT);
            } else {
                completion.insert_text = format!("{}>$0</template>", slot.name);
                completion.insert_text_format = Some(protocol::InsertTextFormat::SNIPPET);
            }
            let mut doc = format!("**Slot:** `{}`\n\n", slot.name);
            if component_names.len() == 1 {
                doc += &format!("**Component:** `{}`", component_names[0]);
            } else {
                doc += &format!("**Components:** `{}`", component_names.join("`, `"));
            }
            set_markdown(&mut completion, doc);
            items.push(completion);
        }
        items
    }
}

/// Distinct non-empty values, sorted.
pub(super) fn unique_sorted_strings(values: Vec<String>) -> Vec<String> {
    let mut result: Vec<String> = values
        .into_iter()
        .filter(|value| !value.is_empty())
        .collect();
    result.sort_unstable();
    result.dedup();
    result
}
