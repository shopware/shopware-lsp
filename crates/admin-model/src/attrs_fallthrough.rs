//! Components a template passes its fallthrough attributes on to.

use swlsp_parser_twig::ast::AstNode;

use crate::*;

/// A component tag that receives the `$attrs` of the component owning the
/// template, as in `<mt-card-original v-bind="$attrs">`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VueAttrsTarget {
    /// The tag name of the wrapped component.
    pub component: String,
    /// Props the tag sets after `$attrs`; what callers pass is ignored.
    pub fixed_props: Vec<String>,
    /// Whether slots are passed on by name, as in
    /// `<template #[name]="data"><slot :name="name" v-bind="data" /></template>`.
    pub slots: bool,
}

/// The components that receive `$attrs` in a template.
pub fn parse_attrs_targets(root: &SyntaxNode) -> Vec<VueAttrsTarget> {
    let mut result = Vec::new();
    for node in twigquery::iterate_nodes(root, &[twigsyntax::HTML_STARTING_TAG]) {
        if let Some(target) = twigast::HtmlStartingTag::cast(node)
            .as_ref()
            .and_then(attrs_target)
            && !result.contains(&target)
        {
            result.push(target);
        }
    }
    result
}

fn attrs_target(tag: &twigast::HtmlStartingTag) -> Option<VueAttrsTarget> {
    let name = tag.name()?;
    if !is_component_tag(name.text()) {
        return None;
    }
    let mut fixed_props: Option<Vec<String>> = None;
    for attribute in tag.attributes() {
        let Some(name) = twigquery::html_attribute_name(attribute.syntax()) else {
            continue;
        };
        if name == "v-bind" {
            if static_html_attribute_value_range(&attribute)
                .is_some_and(|(value, _)| passes_attrs(&value))
            {
                fixed_props = Some(Vec::new());
            }
            continue;
        }
        let Some(fixed) = fixed_props.as_mut() else {
            continue;
        };
        let prop = match normalize_model_argument(&name) {
            Some(argument) if argument.is_empty() => "modelValue".to_owned(),
            Some(argument) => argument,
            None => normalize_prop_name(&name),
        };
        if !prop.is_empty() && !fixed.contains(&prop) {
            fixed.push(prop);
        }
    }
    Some(VueAttrsTarget {
        component: name.text().to_owned(),
        fixed_props: fixed_props?,
        slots: passes_slots(tag),
    })
}

/// Whether a `v-bind` value is `$attrs` or an object spreading it.
fn passes_attrs(value: &str) -> bool {
    let value = value.trim();
    if value == "$attrs" {
        return true;
    }
    value.starts_with('{')
        && value.match_indices("...$attrs").any(|(start, matched)| {
            !value[start + matched.len()..]
                .starts_with(|next: char| next.is_alphanumeric() || "_$.[(?".contains(next))
        })
}

fn passes_slots(tag: &twigast::HtmlStartingTag) -> bool {
    let Some(element) = tag.html_tag() else {
        return false;
    };
    twigquery::iterate_nodes(element.syntax(), &[twigsyntax::HTML_STARTING_TAG])
        .filter(|node| twigquery::html_tag_name(node).as_deref() == Some("template"))
        .filter(|node| twig_slot_owner_starting_tag(node).as_ref() == Some(tag.syntax()))
        .filter_map(twigast::HtmlStartingTag::cast)
        .any(|template| {
            let name = template
                .html_tag()
                .and_then(|element| slot_opening_tag_prefix(element.syntax()))
                .and_then(|opening| dynamic_slot_argument(&opening));
            name.is_some_and(|name| renders_slot(&template, &name))
        })
}

/// The expression in `#[…]` or `v-slot:[…]`. The parser keeps neither as an
/// attribute, so the text of the opening tag is read.
fn dynamic_slot_argument(opening: &str) -> Option<String> {
    let start = ["#[", "v-slot:["].iter().find_map(|directive| {
        opening
            .match_indices(directive)
            .find(|(start, _)| opening[..*start].ends_with(char::is_whitespace))
            .map(|(start, _)| start + directive.len())
    })?;
    let argument = &opening[start..];
    Some(argument[..argument.find(']')?].trim().to_owned())
}

/// Whether `template` renders the slot named by the variable `name`.
fn renders_slot(template: &twigast::HtmlStartingTag, name: &str) -> bool {
    let Some(element) = template.html_tag() else {
        return false;
    };
    twigquery::iterate_nodes(element.syntax(), &[twigsyntax::HTML_STARTING_TAG])
        .filter(|node| twigquery::html_tag_name(node).as_deref() == Some("slot"))
        .filter_map(twigast::HtmlStartingTag::cast)
        .flat_map(|slot| slot.attributes())
        .any(|attribute| {
            matches!(
                twigquery::html_attribute_name(attribute.syntax()).as_deref(),
                Some(":name" | "v-bind:name")
            ) && static_html_attribute_value_range(&attribute)
                .is_some_and(|(value, _)| value.trim() == name)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn targets(source: &str) -> Vec<VueAttrsTarget> {
        parse_template_content(source).attrs_targets
    }

    #[test]
    fn finds_components_receiving_attrs() {
        assert_eq!(
            targets(
                r#"{% block a %}<mt-button v-if="!old" size="small" v-bind="$attrs" variant="primary" :is-new="x" v-model="value" @click="go"></mt-button>
<sw-old v-else v-bind="{ ...$attrs, ...more }" />{% endblock %}
<div v-bind="$attrs"></div><mt-link v-bind="$props" /><mt-a v-bind="$attrs.inner" />
<mt-b v-bind="{ ...$attrs.inner }" /><mt-c :title="$attrs" />"#
            ),
            [
                VueAttrsTarget {
                    component: "mt-button".into(),
                    fixed_props: vec!["variant".into(), "isNew".into(), "modelValue".into()],
                    slots: false,
                },
                VueAttrsTarget {
                    component: "sw-old".into(),
                    ..Default::default()
                },
            ]
        );
    }

    #[test]
    fn finds_forwarded_slots() {
        for (body, slots) in [
            (
                r#"<template v-for="(_, name) in $slots" #[name]="data"><slot :name="name" v-bind="data"></slot></template>"#,
                true,
            ),
            (
                r#"{% block b %}<template v-for="(_, key) in $slots" v-slot:[key]="data"><slot :name="key" v-bind="data" /></template>{% endblock %}"#,
                true,
            ),
            (
                r#"<template #[name]="data"><slot :name="other"></slot></template>"#,
                false,
            ),
            (
                r#"<mt-inner><template #[name]="data"><slot :name="name"></slot></template></mt-inner>"#,
                false,
            ),
            ("<slot></slot>", false),
        ] {
            let source = format!(r#"<mt-card v-bind="$attrs">{body}</mt-card>"#);
            assert_eq!(targets(&source)[0].slots, slots, "{body}");
        }
    }
}
