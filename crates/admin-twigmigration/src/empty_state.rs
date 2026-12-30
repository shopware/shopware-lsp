//! `sw-empty-state` to `mt-empty-state`.
//!
//! The old component falls back to the icon and the description of the
//! current module and renders its description as HTML. The new one gets both
//! passed, as plain text.

use swlsp_parser_js::{query as jsquery, syntax as jssyntax};
use swlsp_parser_twig::ast::{AstNode, HtmlTag, TwigVar};
use swlsp_parser_twig::syntax::{HTML_COMMENT, HTML_TAG, HTML_TEXT, TWIG_COMMENT, TWIG_VAR};
use swlsp_syntax::SyntaxNode;
use swlsp_syntax::rowan::NodeOrToken;

use super::{
    Result, SlotValue, TagEditor, attribute_value, escape_attribute,
    escape_javascript_single_quoted, template_slot_name, unescape_string, unsafe_,
};

const MODULE_DESCRIPTION: &str = "$t($route.meta.$module.description)";
const MODULE_ICON: &str = "$route.meta.$module.icon";

/// What a prop gets, as written between the quotes of its attribute.
enum Value {
    Text(String),
    Code(String),
}

impl Value {
    fn from_slot(slot: &SlotValue) -> Self {
        let value = escape_attribute(&slot.value);
        if slot.expression {
            Self::Code(value)
        } else {
            Self::Text(value)
        }
    }

    fn code(&self) -> String {
        match self {
            Self::Text(text) => format!(
                "'{}'",
                escape_attribute(&escape_javascript_single_quoted(&unescape_string(text)))
            ),
            Self::Code(code) => code.clone(),
        }
    }

    /// Adds what the old component showed for `null` and `undefined`.
    fn or_module(self, fallback: &str) -> Self {
        match self {
            Self::Code(code) if !never_nullish(&code) && code.trim() != fallback => {
                Self::Code(format!("{} ?? {fallback}", operand(&code)))
            }
            value => value,
        }
    }

    fn attribute(&self, name: &str) -> (String, String) {
        let (name, value) = match self {
            Self::Text(text) => (name.to_owned(), text),
            Self::Code(code) => (format!(":{name}"), code),
        };
        // The value may come from an attribute with single quotes.
        (format!("{name}=\"{}\"", value.replace('"', "&quot;")), name)
    }
}

pub(super) fn migrate(editor: &mut TagEditor<'_>) -> Result<()> {
    editor.reject_dynamic_props()?;
    let slots = migrate_slots(editor)?;

    let show = match editor.prop_key("showDescription") {
        Some(key) => {
            let value = prop_value(editor, &key)?;
            editor.delete(&key)?;
            match value {
                Value::Code(code) => Some(code.trim().to_owned()),
                Value::Text(_) => None,
            }
        }
        None => None,
    };
    let subline = editor.prop_key("subline");
    let description = match (slots.description, &subline) {
        (Some(description), _) => description,
        (None, Some(key)) => prop_value(editor, key)?.or_module(MODULE_DESCRIPTION),
        (None, None) => Value::Code(MODULE_DESCRIPTION.to_owned()),
    };
    if matches!(&description, Value::Text(text) if unescape_string(text).contains('<')) {
        return Err(unsafe_(
            "mt-empty-state shows HTML in the description as text",
        ));
    }
    let description = match show.as_deref() {
        None | Some("true") => description,
        Some("false") => Value::Text(String::new()),
        Some(show) => Value::Code(format!("{} ? {} : ''", operand(show), description.code())),
    };
    set_prop(editor, subline.as_deref(), &description, "description")?;

    let icon = editor.prop_key("icon");
    let value = match (slots.icon, &icon) {
        (Some(value), _) => value,
        (None, Some(key)) => prop_value(editor, key)?.or_module(MODULE_ICON),
        (None, None) => Value::Code(MODULE_ICON.to_owned()),
    };
    set_prop(editor, icon.as_deref(), &value, "icon")?;

    if let Some(key) = editor.prop_key("title") {
        let name = if key.starts_with(':') || key.starts_with("v-bind:") {
            ":headline"
        } else {
            "headline"
        };
        editor.rename_attribute(&key, name)?;
    }
    // These only styled the old component.
    for name in ["absolute", "emptyModule", "autoHeight", "color"] {
        if let Some(key) = editor.prop_key(name) {
            editor.delete(&key)?;
        }
    }
    if editor.prop_key("centered").is_none() {
        editor.add_boolean("centered");
    }
    Ok(())
}

/// Replaces the attribute `key`, or adds a new one.
fn set_prop(
    editor: &mut TagEditor<'_>,
    key: Option<&str>,
    value: &Value,
    name: &str,
) -> Result<()> {
    let (text, name) = value.attribute(name);
    match key {
        Some(key) => editor.replace_attribute(key, &text, &name),
        None => {
            editor.add(&text, &name);
            Ok(())
        }
    }
}

fn prop_value(editor: &TagEditor<'_>, key: &str) -> Result<Value> {
    let bound = key.starts_with(':') || key.starts_with("v-bind:");
    let value = editor
        .attribute(key)
        .and_then(|attribute| attribute_value(&attribute));
    match value {
        Some(code) if bound && !code.trim().is_empty() => Ok(Value::Code(code)),
        None | Some(_) if bound => Err(unsafe_(format!("{key} has no value"))),
        value => Ok(Value::Text(value.unwrap_or_default())),
    }
}

/// Props that take over the content of a slot.
#[derive(Default)]
struct Slots {
    description: Option<Value>,
    icon: Option<Value>,
}

fn migrate_slots(editor: &mut TagEditor<'_>) -> Result<Slots> {
    let mut slots = Slots::default();
    let Some(body) = editor.tag.body() else {
        return Ok(slots);
    };
    let mut content = Vec::new();
    for element in body.syntax().children_with_tokens() {
        let node = match element {
            NodeOrToken::Node(node) => node,
            NodeOrToken::Token(token) if token.text().trim().is_empty() => continue,
            NodeOrToken::Token(_) => return Err(description_markup()),
        };
        let template = HtmlTag::cast(node.clone())
            .filter(|tag| tag.name().is_some_and(|name| name.text() == "template"));
        let Some(template) = template else {
            if ![HTML_COMMENT, TWIG_COMMENT].contains(&node.kind()) {
                content.push(node);
            }
            continue;
        };
        let conditional = template.attributes().count() > 1;
        match template_slot_name(&template).as_str() {
            "icon" => {
                let icon = icon_name(&template).filter(|_| !conditional);
                slots.icon = Some(icon.ok_or_else(|| {
                    unsafe_("mt-empty-state shows an icon by name, not the content of a slot")
                })?);
                editor.builder.delete(&node)?;
            }
            "default" => {
                if conditional {
                    return Err(description_markup());
                }
                slots.description = slot_text(&template)?;
                editor.builder.delete(&node)?;
            }
            "actions" => {
                for attribute in template.attributes() {
                    let Some(name) = attribute.name() else {
                        continue;
                    };
                    if let Some(prefix) = name.text().strip_suffix("actions") {
                        let renamed = format!("{prefix}button");
                        editor.builder.replace_range(name.text_range(), renamed)?;
                    }
                }
            }
            name if name.is_empty() || name.starts_with('[') => {
                return Err(unsafe_("the slot of a template is not known"));
            }
            // The old component never rendered it.
            _ => {}
        }
    }
    if let Some(value) = text_of(&content)? {
        slots.description = Some(value);
        for node in &content {
            editor.builder.delete(node)?;
        }
    }
    Ok(slots)
}

fn description_markup() -> super::MigrationError {
    unsafe_("mt-empty-state only has plain text as description")
}

fn slot_text(tag: &HtmlTag) -> Result<Option<Value>> {
    let Some(body) = tag.body() else {
        return Ok(None);
    };
    let tokens = body
        .syntax()
        .children_with_tokens()
        .filter_map(|element| element.into_token());
    if tokens
        .into_iter()
        .any(|token| !token.text().trim().is_empty())
    {
        return Err(description_markup());
    }
    text_of(&body.syntax().children().collect::<Vec<_>>())
}

/// The value of one `{{ }}` or of plain text, also inside a `<p>`, `<span>`
/// or `<div>` without attributes. `None` without content.
fn text_of(nodes: &[SyntaxNode]) -> Result<Option<Value>> {
    if nodes.iter().all(|node| node.kind() == HTML_TEXT) {
        let text: String = nodes.iter().map(|node| node.text().to_string()).collect();
        let text = unescape_string(&text);
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        return Ok((!text.is_empty()).then(|| Value::Text(escape_attribute(&text))));
    }
    let [node] = nodes else {
        return Err(description_markup());
    };
    match node.kind() {
        TWIG_VAR => {
            let expression = TwigVar::cast(node.clone())
                .and_then(|variable| variable.expression())
                .ok_or_else(description_markup)?;
            Ok(Some(Value::from_slot(&SlotValue {
                value: expression.syntax().text().to_string().trim().to_owned(),
                expression: true,
                empty: false,
            })))
        }
        HTML_TAG => {
            let tag = HtmlTag::cast(node.clone()).ok_or_else(description_markup)?;
            let wrapper = tag
                .name()
                .is_some_and(|name| ["p", "span", "div"].contains(&name.text()));
            if !wrapper || tag.attributes().next().is_some() {
                return Err(description_markup());
            }
            slot_text(&tag)
        }
        _ => Err(description_markup()),
    }
}

/// The icon of a slot that holds one `mt-icon` or `sw-icon`.
fn icon_name(template: &HtmlTag) -> Option<Value> {
    let body = template.body()?;
    let mut elements = body
        .syntax()
        .children_with_tokens()
        .filter(|element| !element.to_string().trim().is_empty());
    let icon = HtmlTag::cast(elements.next()?.into_node()?)?;
    if elements.next().is_some() || !["mt-icon", "sw-icon"].contains(&icon.name()?.text()) {
        return None;
    }
    icon.attributes().find_map(|attribute| {
        let value = attribute_value(&attribute)?;
        match attribute.name()?.text() {
            "name" => Some(Value::Text(value)),
            ":name" | "v-bind:name" => Some(Value::Code(value)),
            _ => None,
        }
    })
}

/// Whether an expression always has a value, so that the old component never
/// used its fallback: a string, a translation, or a choice between two.
fn never_nullish(code: &str) -> bool {
    let root = swlsp_parser_js::parse(&unescape_string(code)).tree.root();
    let Some(statement) = root.children().next() else {
        return false;
    };
    let mut nodes = Vec::new();
    let mut separators = Vec::new();
    for element in statement.children_with_tokens() {
        match element {
            NodeOrToken::Node(node) => nodes.push(node),
            NodeOrToken::Token(token) if !token.text().trim().is_empty() => {
                separators.push(token.kind());
            }
            NodeOrToken::Token(_) => {}
        }
    }
    let known = |node: &SyntaxNode| match node.kind() {
        jssyntax::JS_STRING => true,
        jssyntax::JS_CALL_EXPRESSION => {
            jsquery::call_name(node).is_some_and(|name| ["$t", "$tc"].contains(&name.as_str()))
        }
        _ => false,
    };
    match nodes.as_slice() {
        [value] => separators.is_empty() && known(value),
        [.., left, right] => {
            separators.ends_with(&[jssyntax::TK_QUESTION, jssyntax::TK_COLON])
                && known(left)
                && known(right)
        }
        [] => false,
    }
}

/// `code` with parentheses, unless it is one name or path.
fn operand(code: &str) -> String {
    let code = code.trim();
    if code
        .chars()
        .all(|character| character.is_alphanumeric() || "_$.".contains(character))
    {
        code.to_owned()
    } else {
        format!("({code})")
    }
}
