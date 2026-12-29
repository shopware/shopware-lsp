//! The type of a list component's `item` slot prop, read from what the
//! consumer passes to the component.
//!
//! `sw-data-grid` and the other list components are written once for every
//! entity, so their own templates cannot type `item`. The consumer's tag can:
//! `<sw-entity-listing :items="products">`.

use swlsp_parser_twig::ast::{self as twigast, AstNode};

use crate::*;

/// The slot prop that carries one entry of the list.
const ITEM: &str = "item";

/// How a prop of the list component determines the type of its entries.
#[derive(Clone, Copy)]
enum ItemSource {
    /// The prop is the entry itself (`sw-tree-item`).
    Entry,
    /// The prop holds the entries.
    List,
    /// The prop is the repository the component loads the entries with.
    Repository,
    /// The prop names the entity the component loads.
    EntityName,
}

/// Props of the Administration's list components, most specific type first.
const ITEM_SOURCES: [(&str, ItemSource); 9] = [
    (ITEM, ItemSource::Entry),
    ("dataSource", ItemSource::List),
    ("items", ItemSource::List),
    ("collection", ItemSource::List),
    ("entityCollection", ItemSource::List),
    ("options", ItemSource::List),
    ("repository", ItemSource::Repository),
    ("entity", ItemSource::EntityName),
    ("entityName", ItemSource::EntityName),
];

impl AdminComponentIndexer {
    /// Types the `item` prop of `resolved` when its component leaves it
    /// untyped. `visible` are the bindings outside the slot, `owner` the
    /// component the consuming template belongs to. Returns the file the
    /// type is relative to.
    pub(crate) fn type_twig_slot_item(
        &self,
        root: &SyntaxNode,
        resolved: &mut ResolvedTwigScopedSlot,
        visible: &[TwigVueBinding],
        owner: Option<&VueComponent>,
    ) -> IndexResult<Option<String>> {
        let untyped = resolved
            .slot
            .member(ITEM)
            .is_some_and(|member| member.type_.is_empty());
        if !untyped {
            return Ok(None);
        }
        let Some(tag) = twig_scoped_slot_starting_tag(root, &resolved.scope)
            .and_then(|tag| twig_slot_owner_starting_tag(&tag))
            .and_then(twigast::HtmlStartingTag::cast)
        else {
            return Ok(None);
        };
        let Some((type_, context_path)) =
            self.list_item_type(&tag, &resolved.component, visible, owner)?
        else {
            return Ok(None);
        };
        for member in resolved.slot.members.iter_mut().chain(
            resolved
                .contracts
                .iter_mut()
                .flat_map(|contract| contract.slot.members.iter_mut()),
        ) {
            if member.name == ITEM && member.type_.is_empty() {
                member.type_.clone_from(&type_);
            }
        }
        Ok(Some(context_path))
    }

    fn list_item_type(
        &self,
        tag: &twigast::HtmlStartingTag,
        list: &VueComponent,
        visible: &[TwigVueBinding],
        owner: Option<&VueComponent>,
    ) -> IndexResult<Option<(String, String)>> {
        for (prop, source) in ITEM_SOURCES {
            if list.component_prop(prop).is_none() {
                continue;
            }
            let Some((value, bound)) = passed_prop(tag, prop) else {
                continue;
            };
            let literal = matches!(source, ItemSource::EntityName) && value.starts_with('\'');
            let (passed, context_path) = if literal {
                (value, String::new())
            } else if bound {
                let (resolved, found) =
                    self.resolve_twig_vue_iterable_expression_type(&value, visible, owner)?;
                if !found {
                    continue;
                }
                (resolved.type_, resolved.context_path)
            } else {
                (format!("'{value}'"), String::new())
            };
            let type_ = match source {
                ItemSource::Entry => passed,
                ItemSource::List => vue_iterable_binding_type(&passed, 0),
                ItemSource::Repository => repository_entity_type(&passed),
                ItemSource::EntityName => entity_type_of_name(&passed),
            };
            if type_.is_empty() {
                continue;
            }
            // An untyped list (`any[]`) must not hide the repository's entity.
            let shape =
                self.resolve_vue_type(&type_, &context_path, component_live_type_files(owner))?;
            if !shape.members.is_empty() {
                return Ok(Some((type_, context_path)));
            }
        }
        Ok(None)
    }

    /// Enters a slot: its locals shadow the outer `bindings` of the same
    /// name, and a typed `item` becomes a binding itself.
    pub(crate) fn enter_twig_slot_scope(
        &self,
        root: &SyntaxNode,
        bindings: &mut Vec<TwigVueBinding>,
        scope: &TwigScopedSlot,
        template_path: &str,
        owner: Option<&VueComponent>,
    ) -> IndexResult<()> {
        // What the consumer passes is evaluated outside the slot.
        let item = self.twig_slot_item_binding(root, bindings, scope, template_path, owner)?;
        bindings.retain(|outer| {
            scope
                .bindings
                .iter()
                .all(|local| local.local_name != outer.name)
        });
        bindings.extend(item);
        Ok(())
    }

    fn twig_slot_item_binding(
        &self,
        root: &SyntaxNode,
        visible: &[TwigVueBinding],
        scope: &TwigScopedSlot,
        template_path: &str,
        owner: Option<&VueComponent>,
    ) -> IndexResult<Option<TwigVueBinding>> {
        let Some(local) = scope
            .bindings
            .iter()
            .find(|binding| !binding.whole_object && binding.member_name == ITEM)
        else {
            return Ok(None);
        };
        let Some(mut resolved) =
            self.resolve_twig_scoped_slot_impl(root, scope, template_path, owner)?
        else {
            return Ok(None);
        };
        let context_path = self
            .type_twig_slot_item(root, &mut resolved, visible, owner)?
            .unwrap_or_else(|| resolved.slot.file_path.clone());
        let type_ = resolved
            .slot
            .member(ITEM)
            .map(|member| member.type_.clone())
            .unwrap_or_default();
        if type_.is_empty() {
            return Ok(None);
        }
        let shape =
            self.resolve_vue_type(&type_, &context_path, component_live_type_files(owner))?;
        Ok(Some(TwigVueBinding {
            name: local.local_name.clone(),
            kind: TwigVueBindingKind::Slot,
            declaration_range: local.local_range,
            scope_range: scope.template_range,
            expression_range: scope.binding_range,
            component_name: scope.component_name.clone(),
            type_,
            members: shape.members,
            // The component may pass entries it changed or loaded itself.
            members_complete: false,
            type_context_path: context_path,
            ..Default::default()
        }))
    }
}

/// The value the tag passes for `prop`, with whether it is an expression.
fn passed_prop(tag: &twigast::HtmlStartingTag, prop: &str) -> Option<(String, bool)> {
    tag.attributes().into_iter().find_map(|attribute| {
        let name = twigquery::html_attribute_name(attribute.syntax())?;
        let bound = name.starts_with(':') || name.starts_with("v-bind:");
        if !bound && name.starts_with(['@', '#']) || name.starts_with("v-on:") {
            return None;
        }
        let name_range = attribute.name()?.text_range();
        if vue_prop_reference_for_attribute(&name, name_range)?.name != prop {
            return None;
        }
        let (value, _) = static_html_attribute_value_range(&attribute)?;
        Some((value, bound))
    })
}

/// `Entity<'x'>` for `Repository<'x'>`.
fn repository_entity_type(type_: &str) -> String {
    let (name, arguments) = parse_admin_named_type(type_.trim());
    match arguments.as_slice() {
        [entity] if name == "Repository" => entity_type_of_name(entity),
        _ => String::new(),
    }
}

/// `Entity<'x'>` for the string literal type `'x'`.
fn entity_type_of_name(type_: &str) -> String {
    let name = type_.trim().trim_matches(['\'', '"']);
    let quoted = name.len() + 2 == type_.trim().len();
    let valid = name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    if !quoted || name.is_empty() || !valid {
        return String::new();
    }
    format!("Entity<'{name}'>")
}
