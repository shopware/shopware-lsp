//! Completions for the instance API of a component: `$refs`, `$emit` and
//! `$super`.

use std::collections::HashMap;

use swlsp_admin::{
    RefAccess, VueComponent, VueComponentMemberKind, canonical_event_name,
    javascript_emitted_event_at, javascript_ref_access, javascript_super_member_at,
    twig_emitted_event_at, twig_ref_access,
};
use swlsp_lsp::CompletionRequest;
use swlsp_lsp_protocol as protocol;
use swlsp_parser_js::query as jsquery;
use swlsp_syntax::{SyntaxNode, TextRange};

use super::AdminCompletionProvider;
use super::components::{item, mark_admin_completion_deprecated, set_markdown, snippet};
use super::scope::{admin_completion_offset, admin_member_completion_kind, admin_member_detail};
use crate::completion::common::{protocol_range, sort_completion_items, text_edit};

impl AdminCompletionProvider {
    /// Completions below `this.$refs` and in the name of a `this.$emit` or
    /// `this.$super` call; `None` anywhere else.
    pub(super) fn js_instance_completions(
        &self,
        request: &CompletionRequest,
        node: &SyntaxNode,
    ) -> Option<Vec<protocol::CompletionItem>> {
        let index = self.index.as_ref()?;
        let path = || swlsp_uriutil::path(&request.params.text_document.uri).ok();
        if let Some(access) = javascript_ref_access(node) {
            let owners = index.get_components_by_definition_path(&path()?).ok()?;
            return Some(self.ref_completions(&owners, &access));
        }
        if let Some(name) = javascript_emitted_event_at(node) {
            let path = path()?;
            let owners = index.get_components_by_definition_path(&path).ok()?;
            let range = jsquery::string_content_range(&name)?;
            return Some(event_completions(request, &owners, &path, range));
        }
        let name = javascript_super_member_at(node)?;
        self.super_completions(request, &path()?, &name)
    }

    /// The same for `$refs` and `$emit` in a template expression.
    pub(super) fn twig_instance_completions(
        &self,
        request: &CompletionRequest,
        owner: Option<&VueComponent>,
    ) -> Option<Vec<protocol::CompletionItem>> {
        let (root, node) = (request.root.as_ref()?, request.node.as_ref()?);
        let offset = admin_completion_offset(request)?;
        let owners = std::slice::from_ref(owner?);
        if let Some(access) = twig_ref_access(root, request.source(), offset) {
            return Some(self.ref_completions(owners, &access));
        }
        let (_, range) = twig_emitted_event_at(node, request.source(), offset)?;
        Some(event_completions(request, owners, "", range))
    }

    fn ref_completions(
        &self,
        owners: &[VueComponent],
        access: &RefAccess,
    ) -> Vec<protocol::CompletionItem> {
        let mut items: HashMap<String, protocol::CompletionItem> = HashMap::new();
        match access {
            RefAccess::Ref(_) => {
                for owner in owners {
                    for reference in &owner.template_refs {
                        if !is_identifier(&reference.name) {
                            continue;
                        }
                        let array = if reference.repeated { "[]" } else { "" };
                        let mut completion = item(
                            &reference.name,
                            protocol::CompletionItemKind::REFERENCE,
                            format!("<{}>{array}", reference.tag),
                        );
                        set_markdown(
                            &mut completion,
                            format!(
                                "`ref=\"{}\"` in the template of `{}`.",
                                reference.name, owner.name
                            ),
                        );
                        items.entry(reference.name.clone()).or_insert(completion);
                    }
                }
            }
            RefAccess::Member(name, _) => {
                let Some(index) = self.index.as_ref() else {
                    return Vec::new();
                };
                for owner in owners {
                    let Ok(references) = index.resolve_template_ref(owner, name) else {
                        continue;
                    };
                    for reference in references {
                        for member in reference.members() {
                            let mut completion = item(
                                &member.name,
                                admin_member_completion_kind(member.kind),
                                format!(
                                    "{} • {}",
                                    admin_member_detail(&member),
                                    reference.reference.tag
                                ),
                            );
                            if member.kind == VueComponentMemberKind::Method {
                                snippet(&mut completion, format!("{}($0)", member.name));
                            }
                            mark_admin_completion_deprecated(&mut completion, &member.deprecated);
                            items.entry(member.name.clone()).or_insert(completion);
                        }
                    }
                }
            }
        }
        let mut items: Vec<_> = items.into_values().collect();
        sort_completion_items(&mut items);
        items
    }

    /// The methods and computed properties of the overridden or extended
    /// component, the one the call stands in first.
    fn super_completions(
        &self,
        request: &CompletionRequest,
        path: &str,
        name: &SyntaxNode,
    ) -> Option<Vec<protocol::CompletionItem>> {
        let members = self
            .index
            .as_ref()?
            .super_members_at(path, name)
            .ok()
            .flatten()?;
        let edit_range =
            protocol_range(jsquery::string_content_range(name)?, request.line_index()?);
        let enclosing = name
            .ancestors()
            .filter_map(|node| jsquery::method_name(&node))
            .find(|method| members.names.contains(method));
        let mut items: Vec<_> = members
            .members
            .iter()
            .map(|member| {
                let mut completion = item(
                    &member.name,
                    admin_member_completion_kind(member.kind),
                    format!("{} • {}", admin_member_detail(member), members.component),
                );
                completion.text_edit = Some(text_edit(edit_range, member.name.clone()));
                mark_admin_completion_deprecated(&mut completion, &member.deprecated);
                if enclosing.as_ref() == Some(&member.name) {
                    completion.preselect = true;
                    completion.sort_text = format!("!{}", member.name);
                }
                completion
            })
            .collect();
        sort_completion_items(&mut items);
        Some(items)
    }
}

/// The events `owners` declare or emit. The unfinished name at `range` is
/// itself found as an emitted event, so it is left out unless it occurs
/// elsewhere too.
fn event_completions(
    request: &CompletionRequest,
    owners: &[VueComponent],
    path: &str,
    range: TextRange,
) -> Vec<protocol::CompletionItem> {
    let Some(line_index) = request.line_index() else {
        return Vec::new();
    };
    let edit_range = protocol_range(range, line_index);
    let mut items: HashMap<String, protocol::CompletionItem> = HashMap::new();
    for owner in owners {
        for event in owner.component_events() {
            let declared = owner.declared_emits.contains(&event.name);
            if !declared
                && event.name_range.start_line == edit_range.start.line
                && event.name_range.end_character >= edit_range.start.character
                && event.name_range.start_character <= edit_range.end.character
                && swlsp_uriutil::filepath::clean(&event.file_path)
                    == swlsp_uriutil::filepath::clean(path)
                && !occurs_twice(request.source(), &event.name)
            {
                continue;
            }
            let mut completion = item(
                &event.name,
                protocol::CompletionItemKind::EVENT,
                format!("component event • {}", owner.name),
            );
            if !event.documentation.is_empty() {
                set_markdown(&mut completion, event.documentation.clone());
            }
            completion.text_edit = Some(text_edit(edit_range, event.name.clone()));
            items
                .entry(canonical_event_name(&event.name))
                .or_insert(completion);
        }
    }
    let mut items: Vec<_> = items.into_values().collect();
    sort_completion_items(&mut items);
    items
}

fn occurs_twice(source: &str, name: &str) -> bool {
    ['\'', '"', '`']
        .iter()
        .map(|quote| source.matches(&format!("{quote}{name}{quote}")).count())
        .sum::<usize>()
        > 1
}

fn is_identifier(name: &str) -> bool {
    !name.starts_with(|first: char| first.is_ascii_digit())
        && name
            .chars()
            .all(|character| character.is_alphanumeric() || matches!(character, '_' | '$'))
}
