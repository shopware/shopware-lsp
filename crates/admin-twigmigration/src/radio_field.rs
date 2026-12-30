//! `sw-radio-field` to `mt-radio-group-root`, which has an item for each
//! option instead of an `options` prop.

use swlsp_parser_twig::ast::{AstNode, HtmlTag};
use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax::HTML_TAG;
use swlsp_syntax::SyntaxNodeExt;

use super::{Result, TagEditor, attribute_value, unsafe_};

const INDENT: &str = "    ";

/// Builds the whole element anew. The ids of the items start with `name`,
/// the name of the template.
pub(super) fn migrate(editor: &mut TagEditor<'_>, name: &str) -> Result<()> {
    editor.reject_dynamic_props()?;
    if editor
        .tag
        .body()
        .is_some_and(|body| !body.syntax().text().to_string().trim().is_empty())
    {
        return Err(unsafe_("the items of mt-radio-group-root have no slots"));
    }
    if is_repeated(&editor.tag) {
        return Err(unsafe_(
            "in a loop or a scoped slot, the ids of the items would repeat",
        ));
    }
    let mut attributes = Vec::new();
    let mut options = None;
    let mut block = false;
    for attribute in editor.starting.attributes() {
        let text = attribute.syntax().text().to_string().trim().to_owned();
        let Some(key) = attribute.name().map(|name| name.text().to_owned()) else {
            return Err(unsafe_("an attribute has no name"));
        };
        let value = text.strip_prefix(&key).unwrap_or_default();
        let bound = key.starts_with(':') || key.starts_with("v-bind:");
        let prop = key.trim_start_matches("v-bind:").trim_start_matches(':');
        let prefix = if bound { ":" } else { "" };
        match prop.replace('-', "").to_ascii_lowercase().as_str() {
            "options" => {
                options = attribute_value(&attribute)
                    .filter(|value| bound && !value.trim().is_empty())
                    .map(|expression| {
                        let quote = if value.ends_with('\'') { '\'' } else { '"' };
                        format!(
                            "v-for={quote}(option, index) in {}{quote}",
                            expression.trim()
                        )
                    });
            }
            "block" if !bound => block = true,
            "block" => {
                return Err(unsafe_("a bound block needs a decision between two items"));
            }
            "aibadge" | "isinvalid" => {
                return Err(unsafe_("mt-radio-group-root has no aiBadge and isInvalid"));
            }
            "isinherited"
            | "isinheritancefield"
            | "disableinheritancetoggle"
            | "mapinheritance"
            | "@inheritancerestore"
            | "@inheritanceremove"
            | "von:inheritancerestore"
            | "von:inheritanceremove" => {
                return Err(unsafe_("mt-radio-group-root has no inheritance"));
            }
            "bordered" | "required" | "identification" => {}
            "vmodel:value" => attributes.push(format!("v-model{value}")),
            "value" => attributes.push(format!("{prefix}model-value{value}")),
            "@update:value" | "von:update:value" => {
                attributes.push(format!("@update:model-value{value}"));
            }
            "description" => attributes.push(format!("{prefix}hint{value}")),
            _ => attributes.push(text),
        }
    }
    let Some(options) = options else {
        return Err(unsafe_("without bound options there are no items"));
    };

    let node = editor.tag.syntax().clone();
    let start = usize::from(node.range_trimmed_trivia().start());
    let line = editor.source[..start].rsplit('\n').next().unwrap_or("");
    let indent = &line[..line.len() - line.trim_start().len()];
    let number = twigquery::iterate_nodes(&editor.root(), &[HTML_TAG])
        .take_while(|other| *other != node)
        .filter_map(HtmlTag::cast)
        .filter_map(|tag| tag.name())
        .filter(|name| ["sw-radio-field", "mt-radio-group-root"].contains(&name.text()))
        .count()
        + 1;
    let item = if block {
        "mt-radio-group-card-item"
    } else {
        "mt-radio-group-item"
    };
    let mut item_attributes = vec![
        options,
        format!(":id=\"`{name}-radio-{number}-${{index}}`\""),
        ":key=\"index\"".to_owned(),
        ":value=\"option.value\"".to_owned(),
        ":label=\"option.name\"".to_owned(),
        ":disabled=\"option.disabled\"".to_owned(),
    ];
    if block {
        item_attributes.push(":description=\"option.description\"".to_owned());
    }
    let list = format!("{indent}{INDENT}");
    let element = [
        element_start("mt-radio-group-root", &attributes, indent, ">"),
        format!("{list}<mt-radio-group-list>"),
        format!(
            "{list}{INDENT}{}",
            element_start(item, &item_attributes, &format!("{list}{INDENT}"), "/>")
        ),
        format!("{list}</mt-radio-group-list>"),
        format!("{indent}</mt-radio-group-root>"),
    ];
    editor
        .builder
        .replace_range(node.range_trimmed_trivia(), element.join("\n"))?;
    Ok(())
}

fn element_start(name: &str, attributes: &[String], indent: &str, end: &str) -> String {
    match attributes {
        [] => format!("<{name}{end}"),
        [attribute] => format!("<{name} {attribute}{end}"),
        _ => {
            let separator = format!("\n{indent}{INDENT}");
            let attributes = attributes.join(&separator);
            format!("<{name}{separator}{attributes}\n{indent}{end}")
        }
    }
}

/// Whether the element is in a `v-for` or in a slot with props, which can
/// render more than once.
fn is_repeated(tag: &HtmlTag) -> bool {
    tag.syntax()
        .ancestors()
        .filter_map(HtmlTag::cast)
        .flat_map(|tag| tag.attributes().collect::<Vec<_>>())
        .any(|attribute| {
            attribute.name().is_some_and(|name| {
                let name = name.text();
                name == "v-for"
                    || attribute.value().is_some()
                        && (name.starts_with('#') || name.starts_with("v-slot"))
            })
        })
}
