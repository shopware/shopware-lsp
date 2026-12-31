//! What the old `sw-*` components had and their `mt-*` replacements do not.
//!
//! A tag that was only renamed keeps props, events and slots that have no
//! effect any more. Vue does not complain about them.

use swlsp_parser_twig::ast::{AstNode, HtmlAttribute, HtmlTag};
use swlsp_rewrite::{Builder, Edit};
use swlsp_syntax::{SyntaxNode, TextRange};

use super::{
    CheckboxModel, Result, SlotPolicy, TagEditor, attribute_value, binding, migrate_router_link,
    same_value, template_slot_name,
};

/// A part of the component API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Api<'a> {
    Prop(&'a str),
    Event(&'a str),
    Slot(&'a str),
}

/// A use of an old API, with the edits that replace it.
#[derive(Debug, Clone)]
pub struct Leftover {
    pub range: TextRange,
    pub message: String,
    /// `None` when the replacement needs a decision.
    pub edits: Option<Vec<Edit>>,
}

/// What became of an old prop.
#[derive(Debug, Clone, Copy)]
enum Fate {
    Renamed(&'static str),
    /// `true` for the new prop is `false` for the old one.
    Inverted(&'static str),
    /// A boolean that is now one value of another prop.
    Value(&'static str, &'static str),
    /// A link that is now a click handler.
    ClickHandler,
    Removed,
    /// Gone, and what to do instead takes a decision.
    Instead(&'static str),
}

const VALUE_FIELDS: &[&str] = &[
    "mt-colorpicker",
    "mt-datepicker",
    "mt-email-field",
    "mt-number-field",
    "mt-password-field",
    "mt-progress-bar",
    "mt-select",
    "mt-switch",
    "mt-text-field",
    "mt-textarea",
    "mt-url-field",
];

/// The old props of `tag`, by their name in lower case without hyphens.
fn old_prop(tag: &str, prop: &str) -> Option<(&'static str, Fate)> {
    use Fate::*;
    Some(match (tag, prop) {
        (_, "value") if VALUE_FIELDS.contains(&tag) => ("value", Renamed("modelValue")),
        ("mt-checkbox", "value") => ("value", Renamed("checked")),
        ("mt-checkbox", "partlychecked") => ("partlyChecked", Renamed("partial")),
        ("mt-switch", "partlychecked") => ("partlyChecked", Removed),
        ("mt-checkbox" | "mt-switch", "ghostvalue") => ("ghostValue", Removed),
        ("mt-checkbox" | "mt-switch", "padded") => ("padded", Removed),
        ("mt-switch", "size") => ("size", Removed),
        ("mt-switch", "nomargintop") => ("noMarginTop", Renamed("removeTopMargin")),
        ("mt-text-field" | "mt-email-field", "aibadge") => ("aiBadge", Removed),
        (
            "mt-text-field" | "mt-email-field" | "mt-password-field" | "mt-url-field",
            "isinvalid",
        ) => ("isInvalid", Instead("pass an 'error' object")),
        ("mt-icon", "small") => ("small", Value("size", "16px")),
        ("mt-icon", "large") => ("large", Value("size", "32px")),
        ("mt-banner", "showicon") => ("showIcon", Inverted("hideIcon")),
        ("mt-banner", "appearance") => ("appearance", Removed),
        ("mt-banner", "notificationindex") => ("notificationIndex", Renamed("bannerIndex")),
        ("mt-button", "routerlink") => ("routerLink", ClickHandler),
        ("mt-card", "aibadge") => (
            "aiBadge",
            Instead("put an sw-ai-copilot-badge into the slot 'title'"),
        ),
        ("mt-card", "contentpadding") => ("contentPadding", Removed),
        ("mt-select", "aside") => ("aside", Removed),
        ("mt-tabs", "alignright") => ("alignRight", Removed),
        _ => return None,
    })
}

/// The value that replaces an old one, for props that kept their name.
pub fn replaced_value(tag: &str, prop: &str, value: &str) -> Option<&'static str> {
    Some(match (tag, prop, value) {
        ("mt-banner", "variant", "success") => "positive",
        ("mt-banner", "variant", "error") => "critical",
        ("mt-banner", "variant", "warning") => "attention",
        ("mt-button", "variant", "danger" | "ghost-danger") => "critical",
        ("mt-button", "variant", "ghost") => "primary",
        (
            "mt-email-field" | "mt-password-field" | "mt-text-field" | "mt-url-field",
            "size",
            "medium",
        ) => "default",
        _ => return None,
    })
}

/// Whether [`replaced_value`] needs the prop `ghost` next to it.
pub fn is_ghost_variant(tag: &str, value: &str) -> bool {
    tag == "mt-button" && ["ghost", "ghost-danger"].contains(&value)
}

/// The leftovers of one `mt-*` element. `declares` tells what the component
/// of the project has: nothing that it still has is a leftover, and nothing
/// that it does not have is a replacement.
pub fn leftovers(
    source: &str,
    node: &SyntaxNode,
    checkbox: CheckboxModel,
    declares: &dyn Fn(Api<'_>) -> bool,
) -> Vec<Leftover> {
    let Some(tag) = HtmlTag::cast(node.clone()) else {
        return Vec::new();
    };
    let Some(name) = tag.name().map(|name| name.text().to_owned()) else {
        return Vec::new();
    };
    let context = Leftovers {
        source,
        tag,
        name,
        checkbox,
        declares,
    };
    let attributes = context.tag.attributes().collect::<Vec<_>>();
    attributes
        .iter()
        .filter_map(|attribute| context.attribute(attribute))
        .chain(context.slots())
        .collect()
}

/// The value bindings that one `mt-*` element has twice. Templates for several
/// Shopware versions bind the old and the new name of a prop; after a rename,
/// both are the same, and a listener runs twice.
pub fn duplicate_bindings(source: &str, node: &SyntaxNode) -> Vec<Leftover> {
    let Some(tag) = HtmlTag::cast(node.clone()) else {
        return Vec::new();
    };
    let Some(name) = tag.name().filter(|name| name.text().starts_with("mt-")) else {
        return Vec::new();
    };
    let mut first: Vec<(String, String, Vec<String>, HtmlAttribute)> = Vec::new();
    let mut result = Vec::new();
    for attribute in tag.attributes() {
        let Some(token) = attribute.name() else {
            continue;
        };
        let (key, modifiers) = binding(token.text());
        // A static value and a bound one set the same prop.
        let label = match key.strip_prefix(':').unwrap_or(&key) {
            "vmodel" => "v-model",
            "vmodel:checked" => "v-model:checked",
            "modelvalue" => "model-value",
            "checked" => "checked",
            "@update:modelvalue" => "@update:model-value",
            "@update:checked" => "@update:checked",
            _ => continue,
        };
        let modifiers = modifiers.into_iter().map(str::to_owned).collect::<Vec<_>>();
        let Some((_, first_key, first_modifiers, existing)) =
            first.iter().find(|(existing, ..)| existing == label)
        else {
            first.push((label.to_owned(), key, modifiers, attribute));
            continue;
        };
        let same =
            *first_key == key && *first_modifiers == modifiers && same_value(existing, &attribute);
        let message = format!("{} binds '{label}' twice", name.text());
        result.push(Leftover {
            range: token.text_range(),
            message: if same {
                message
            } else {
                format!("{message} with different values; keep the one the field should use")
            },
            edits: same.then(|| delete_attribute(source, &attribute)).flatten(),
        });
    }
    result
}

fn delete_attribute(source: &str, attribute: &HtmlAttribute) -> Option<Vec<Edit>> {
    let mut builder = Builder::new(source);
    builder.delete(attribute.syntax()).ok()?;
    builder.finish().ok()
}

struct Leftovers<'a> {
    source: &'a str,
    tag: HtmlTag,
    name: String,
    checkbox: CheckboxModel,
    declares: &'a dyn Fn(Api<'_>) -> bool,
}

impl Leftovers<'_> {
    fn edit(&self, change: impl FnOnce(&mut TagEditor<'_>) -> Result<()>) -> Option<Vec<Edit>> {
        let mut editor = TagEditor::new(self.source, self.tag.clone()).ok()?;
        change(&mut editor).ok()?;
        editor.finish().ok()
    }

    fn attribute(&self, attribute: &HtmlAttribute) -> Option<Leftover> {
        let token = attribute.name()?;
        let key = token.text();
        let tag = &self.name;
        let leftover = |message: String, edits| {
            Some(Leftover {
                range: token.text_range(),
                message,
                edits,
            })
        };
        if let Some(event) = key.strip_prefix('@').or_else(|| key.strip_prefix("v-on:")) {
            if (self.declares)(Api::Event(event)) {
                return None;
            }
            return match event {
                "update:value" => {
                    let (new, _) = self.new_value()?;
                    leftover(
                        format!("{tag} does not emit '{event}'; use 'update:{new}'"),
                        self.edit(|editor| editor.rename_attribute(key, &format!("@update:{new}"))),
                    )
                }
                "base-field-mounted"
                    if ["mt-text-field", "mt-email-field", "mt-password-field"]
                        .contains(&tag.as_str()) =>
                {
                    leftover(
                        format!("{tag} does not emit '{event}'"),
                        self.edit(|editor| editor.delete(key)),
                    )
                }
                _ => None,
            };
        }
        if key == "v-model:value" {
            let (new, model) = self.new_value()?;
            if (self.declares)(Api::Prop("value")) {
                return None;
            }
            return leftover(
                format!("{tag} has no prop 'value'; use '{model}' for '{new}'"),
                self.edit(|editor| editor.rename_attribute(key, model)),
            );
        }
        if key.starts_with("v-") && !key.starts_with("v-bind:") || key.starts_with('#') {
            return None;
        }
        let bound = key.starts_with(':') || key.starts_with("v-bind:");
        let prop = key.strip_prefix("v-bind").unwrap_or(key);
        let prop = prop.strip_prefix(':').unwrap_or(prop);
        let (old, fate) = old_prop(tag, &prop.replace('-', "").to_ascii_lowercase())?;
        if (self.declares)(Api::Prop(old)) {
            return None;
        }
        let no_prop = format!("{tag} has no prop '{old}'");
        let prefix = if bound { ":" } else { "" };
        match fate {
            Fate::Renamed(new) => {
                let new = match old {
                    "value" => self.new_value()?.0,
                    _ => new,
                };
                if old != "value" && !(self.declares)(Api::Prop(new)) {
                    return None;
                }
                let new = kebab_case(new);
                leftover(
                    format!("{no_prop}; use '{new}'"),
                    self.edit(|editor| editor.rename_attribute(key, &format!("{prefix}{new}"))),
                )
            }
            Fate::Value(new, value) => leftover(
                format!("{no_prop}; use {new}=\"{value}\""),
                // A bound flag may be off.
                (!bound)
                    .then(|| {
                        self.edit(|editor| {
                            editor.replace_attribute(key, &format!("{new}=\"{value}\""), new)
                        })
                    })
                    .flatten(),
            ),
            Fate::Inverted(new) => {
                let new = kebab_case(new);
                let value = attribute_value(attribute);
                let value = value.as_deref().map(str::trim);
                leftover(
                    format!("{no_prop}; use '{new}' for the opposite"),
                    self.edit(|editor| match value {
                        Some("false") if bound => editor.replace_attribute(key, &new, &new),
                        Some("true") if bound => editor.delete(key),
                        Some(expression) if bound && !expression.contains('"') => {
                            let text = format!(":{new}=\"!({expression})\"");
                            editor.replace_attribute(key, &text, &format!(":{new}"))
                        }
                        _ if bound => Err(super::unsafe_("the value needs a look")),
                        _ => editor.delete(key),
                    }),
                )
            }
            Fate::ClickHandler => leftover(
                format!("{no_prop}; use @click with $router.push()"),
                self.edit(migrate_router_link),
            ),
            Fate::Removed => leftover(no_prop, self.edit(|editor| editor.delete(key))),
            Fate::Instead(advice) => leftover(format!("{no_prop}; {advice}"), None),
        }
    }

    /// What `value` is called now, and its `v-model`.
    fn new_value(&self) -> Option<(&'static str, &'static str)> {
        let (_, Fate::Renamed(new)) = old_prop(&self.name, "value")? else {
            return None;
        };
        let has = |prop| (self.declares)(Api::Prop(prop));
        if new == "checked"
            && has("checked")
            && (self.checkbox == CheckboxModel::Checked || !has("modelValue"))
        {
            return Some(("checked", "v-model:checked"));
        }
        has("modelValue").then_some(("model-value", "v-model"))
    }

    fn slots(&self) -> Vec<Leftover> {
        let Some(body) = self.tag.body() else {
            return Vec::new();
        };
        let tag = &self.name;
        let mut result = Vec::new();
        for child in body.syntax().children().filter_map(HtmlTag::cast) {
            let Some(name) = child.name() else {
                continue;
            };
            if name.text() == "option" && tag == "mt-select" {
                // One edit replaces all of them.
                result.push(Leftover {
                    range: name.text_range(),
                    message: format!("{tag} does not render <option>; use the prop 'options'"),
                    edits: self.edit(|editor| editor.migrate_select_options()),
                });
                break;
            }
            if name.text() != "template" {
                continue;
            }
            let slot = template_slot_name(&child);
            if (self.declares)(Api::Slot(&slot)) {
                continue;
            }
            let Some(range) = child.attributes().find_map(|attribute| {
                let name = attribute.name()?;
                (name.text().ends_with(&slot) && name.text().starts_with(['#', 'v']))
                    .then(|| name.text_range())
            }) else {
                continue;
            };
            let no_slot = format!("{tag} has no slot '{slot}'");
            let field = VALUE_FIELDS.contains(&tag.as_str()) && tag != "mt-progress-bar";
            let conditional = child.attributes().count() > 1;
            let leftover = match slot.as_str() {
                "label" if field => (
                    format!("{no_slot}; use the prop 'label'"),
                    self.edit(|editor| {
                        if conditional {
                            return Err(super::unsafe_("the slot has a condition"));
                        }
                        editor.migrate_slot_props(&[("label", SlotPolicy::ToProp)])
                    }),
                ),
                "hint" if ["mt-checkbox", "mt-switch"].contains(&tag.as_str()) => {
                    (format!("{no_slot}; use the prop 'help-text'"), None)
                }
                "actions" if tag == "mt-banner" => {
                    (format!("{no_slot}; put the actions into its content"), None)
                }
                _ => continue,
            };
            result.push(Leftover {
                range,
                message: leftover.0,
                edits: leftover.1,
            });
        }
        result
    }
}

fn kebab_case(name: &str) -> String {
    let mut result = String::with_capacity(name.len() + 2);
    for character in name.chars() {
        if character.is_ascii_uppercase() {
            result.push('-');
        }
        result.push(character.to_ascii_lowercase());
    }
    result
}
