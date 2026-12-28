//! The plugins of the shop, as Shopware's kernel writes them into the
//! compiled container: the parameter `kernel.plugin_infos`.

use serde::{Deserialize, Serialize};
use swlsp_parser_xml::query as xmlquery;
use swlsp_syntax::{SyntaxNode, Tree};

use crate::util::xml_attr;

/// A plugin the shop knew when its container was compiled.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompiledPlugin {
    pub name: String,
    pub base_class: String,
    pub active: bool,
}

/// The plugins in a compiled container. Empty for a container of the test
/// environment, whose plugins are not those of the shop.
pub(crate) fn parse_xml_plugins_tree(tree: Option<&Tree>) -> Vec<CompiledPlugin> {
    let Some(parameters) = tree.and_then(|tree| {
        tree.root()
            .descendants()
            .find(|node| xmlquery::element_name(node).as_deref() == Some("parameters"))
    }) else {
        return Vec::new();
    };
    let parameters = xmlquery::child_elements(&parameters, &["parameter"]);
    let named = |name: &str| {
        parameters
            .iter()
            .find(|parameter| xml_attr(parameter, "key") == name)
    };
    if named("kernel.environment").is_some_and(|name| text(name) == "test") {
        return Vec::new();
    }
    let Some(plugins) = named("kernel.plugin_infos") else {
        return Vec::new();
    };
    xmlquery::child_elements(plugins, &["parameter"])
        .iter()
        .map(|plugin| {
            let mut result = CompiledPlugin::default();
            for field in xmlquery::child_elements(plugin, &["parameter"]) {
                match xml_attr(&field, "key").as_str() {
                    "name" => result.name = text(&field),
                    "baseClass" => result.base_class = text(&field),
                    "active" => result.active = text(&field) == "true",
                    _ => {}
                }
            }
            result
        })
        .filter(|plugin| !plugin.base_class.is_empty())
        .collect()
}

fn text(node: &SyntaxNode) -> String {
    xmlquery::text_content(node).trim().to_owned()
}
