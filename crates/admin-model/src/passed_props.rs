//! What a template passes to the props of the components it uses.

use swlsp_parser_twig::ast::AstNode;

use crate::*;

/// The bound props of every tag of one component in one template.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VuePassedProps {
    pub props: Vec<VuePassedProp>,
}

/// One value a template passes, as in `<sw-order-user-card :order="order">`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VuePassedProp {
    /// The canonical prop name.
    pub name: String,
    /// A static member path. Empty for a value nothing is known about.
    pub expression: String,
    /// The `v-for` aliases `expression` starts from, outermost first.
    pub aliases: Vec<VuePassedPropAlias>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VuePassedPropAlias {
    pub name: String,
    pub iterable: String,
    pub ordinal: usize,
}

/// The passed props of a template by the tag name of the component.
pub type TemplatePassedProps = BTreeMap<String, VuePassedProps>;

/// The key of what a template passes to whatever its `<router-view>` renders.
pub const ROUTER_VIEW: &str = "router-view";

/// Adds what one starting tag passes. `bindings` and `slots` are those of the
/// whole template.
pub(crate) fn collect_passed_props(
    result: &mut TemplatePassedProps,
    tag: &twigast::HtmlStartingTag,
    bindings: &[TwigVueBinding],
    slots: &[TwigScopedSlot],
) {
    let Some(component) = tag.name() else {
        return;
    };
    let component = if is_component_tag(component.text()) {
        component.text().to_owned()
    } else if component.text() == "component" && renders_route(tag, slots) {
        ROUTER_VIEW.to_owned()
    } else {
        return;
    };
    for attribute in tag.attributes() {
        let Some(name) = bound_prop(&attribute) else {
            continue;
        };
        let Some((value, range)) = static_html_attribute_value_range(&attribute) else {
            continue;
        };
        if is_value_literal(&value) {
            continue;
        }
        let offset = u32::from(range.start());
        let mut visible = twig_vue_bindings_at_offset_impl(bindings, offset);
        let slots = twig_scoped_slots_at_offset_impl(slots, offset);
        let (expression, aliases) = match passed_aliases(&value, &mut visible, &slots) {
            Some(aliases) => (value, aliases),
            None => Default::default(),
        };
        let passed = VuePassedProp {
            name,
            expression,
            aliases,
        };
        let props = &mut result.entry(component.clone()).or_default().props;
        if !props.contains(&passed) {
            props.push(passed);
        }
    }
}

/// Whether the tag is the `<component :is="Component">` of
/// `<router-view v-slot="{ Component }">`.
fn renders_route(tag: &twigast::HtmlStartingTag, slots: &[TwigScopedSlot]) -> bool {
    tag.attributes().any(|attribute| {
        let name = twigquery::html_attribute_name(attribute.syntax()).unwrap_or_default();
        if name != ":is" && name != "v-bind:is" {
            return false;
        }
        let Some((value, range)) = static_html_attribute_value_range(&attribute) else {
            return false;
        };
        let Some(path) = vue_static_template_expression(&value) else {
            return false;
        };
        twig_scoped_slots_at_offset_impl(slots, u32::from(range.start()))
            .last()
            .is_some_and(|slot| {
                slot.component_name == ROUTER_VIEW && router_view_component_path(slot, &path)
            })
    })
}

fn bound_prop(attribute: &twigast::HtmlAttribute) -> Option<String> {
    let name = twigquery::html_attribute_name(attribute.syntax())?;
    let prop = match normalize_model_argument(&name) {
        Some(argument) if argument.is_empty() => "modelValue".to_owned(),
        Some(argument) => argument,
        None if name.starts_with(':') || name.starts_with("v-bind:") => normalize_prop_name(&name),
        None => return None,
    };
    (!prop.is_empty() && prop != "is").then_some(prop)
}

/// Literals are no entity, and most bound attributes are one.
fn is_value_literal(value: &str) -> bool {
    matches!(value, "true" | "false" | "null" | "undefined")
        || value.starts_with(|first: char| first.is_ascii_digit() || "'\"`!-".contains(first))
}

/// The aliases the static path `expression` depends on. `None` when it is no
/// static path or starts from a slot local.
fn passed_aliases(
    expression: &str,
    visible: &mut Vec<TwigVueBinding>,
    slots: &[TwigScopedSlot],
) -> Option<Vec<VuePassedPropAlias>> {
    let root = vue_static_template_expression(expression)?
        .first()?
        .name
        .clone();
    let alias = visible.iter().rposition(|binding| binding.name == root);
    let slot = slots.iter().rev().find(|slot| {
        slot.bindings
            .iter()
            .any(|binding| binding.local_name == root)
    });
    let Some(alias) = alias.map(|index| visible[index].clone()) else {
        return slot.is_none().then(Vec::new);
    };
    if slot.is_some_and(|slot| slot.template_range.len() <= alias.scope_range.len()) {
        return None;
    }
    // The iterable sees only what surrounds the `v-for`.
    visible.retain(|binding| binding.scope_range.len() > alias.scope_range.len());
    let outer_slots: Vec<TwigScopedSlot> = slots
        .iter()
        .filter(|slot| slot.template_range.len() >= alias.scope_range.len())
        .cloned()
        .collect();
    let mut aliases = passed_aliases(&alias.iterable, visible, &outer_slots)?;
    aliases.push(VuePassedPropAlias {
        name: alias.name,
        iterable: alias.iterable,
        ordinal: alias.ordinal,
    });
    Some(aliases)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passed(source: &str) -> Vec<(String, String, String, Vec<String>)> {
        let root = swlsp_parser_twig::parse(source).root();
        parse_admin_twig_template(&root, source, "", &LineIndex::new(source))
            .1
            .into_iter()
            .flat_map(|(component, passed)| {
                passed.props.into_iter().map(move |prop| {
                    let aliases = prop
                        .aliases
                        .iter()
                        .map(|alias| format!("{} in {}", alias.name, alias.iterable))
                        .collect();
                    (component.clone(), prop.name, prop.expression, aliases)
                })
            })
            .collect()
    }

    fn row(
        component: &str,
        prop: &str,
        expression: &str,
        aliases: &[&str],
    ) -> (String, String, String, Vec<String>) {
        (
            component.to_owned(),
            prop.to_owned(),
            expression.to_owned(),
            aliases.iter().map(|alias| (*alias).to_owned()).collect(),
        )
    }

    #[test]
    fn collects_bound_props() {
        assert_eq!(
            passed(
                r#"<sw-card :order-item="order.item" v-bind:tax="tax" v-model:value="price"
                    v-model="model" title="order" :large="true" :size="3" :label="'x'"
                    :sum="a + b" @change="order" /><div :order="order"></div>"#
            ),
            [
                row("sw-card", "orderItem", "order.item", &[]),
                row("sw-card", "tax", "tax", &[]),
                row("sw-card", "value", "price", &[]),
                row("sw-card", "modelValue", "model", &[]),
                row("sw-card", "sum", "", &[]),
            ]
        );
    }

    #[test]
    fn collects_what_a_router_view_passes() {
        for source in [
            r#"<router-view :order="order" />"#,
            r#"<router-view v-slot="{ Component }"><component :is="Component" :order="order" /></router-view>"#,
            r#"<router-view v-slot="{ Component: View }"><component :is="View" :order="order" /></router-view>"#,
            r#"<router-view><template #default="slot"><component :is="slot.Component" :order="order" /></template></router-view>"#,
        ] {
            assert_eq!(passed(source), [row(ROUTER_VIEW, "order", "order", &[])]);
        }
        assert_eq!(
            passed(
                r#"<router-view v-slot="{ Component }"><component :is="other" :order="order" /></router-view>"#
            ),
            []
        );
    }

    #[test]
    fn follows_aliases_but_not_slot_locals() {
        assert_eq!(
            passed(
                r#"<div v-for="order in orders"><sw-item v-for="item in order.items" :item="item" /></div>"#
            ),
            [row(
                "sw-item",
                "item",
                "item",
                &["order in orders", "item in order.items"]
            )]
        );
        assert_eq!(
            passed(
                r#"<sw-grid><template #column="{ item }"><sw-item :item="item" :order="order" /></template></sw-grid>"#
            ),
            [
                row("sw-item", "item", "", &[]),
                row("sw-item", "order", "order", &[]),
            ]
        );
    }
}
