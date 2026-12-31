//! Symfony configuration: the root names in PHP and YAML, and the options and
//! their values in YAML.

use std::sync::Arc;

use swlsp_lsp::{CompletionProvider, CompletionRequest, Context};
use swlsp_lsp_protocol::{self as protocol, CompletionItemKind};
use swlsp_php::PhpIndex;
use swlsp_symfonyconfig::{
    ConfigOption, Cursor, Index, NodeKind, OptionDefault, Position, cursor_at, is_config_file,
    option_markdown, same_key,
};

use super::{item, markdown, strings};
use crate::completion::common::{is_yaml_file, protocol_range, sort_completion_items, text_edit};
use crate::completion::symfony::request_offset;

/// The keys that Symfony itself reads in every config file.
const BUILT_IN_KEYS: &[(&str, &str)] = &[
    ("imports", "Other config files to load"),
    ("parameters", "Container parameters"),
    ("services", "Service definitions"),
];

pub struct SymfonyConfigCompletionProvider {
    index: Arc<Index>,
    php: Option<PhpIndex>,
}

impl SymfonyConfigCompletionProvider {
    pub fn new(index: Arc<Index>, php: Option<PhpIndex>) -> Self {
        Self { index, php }
    }

    fn root_items(&self) -> Vec<protocol::CompletionItem> {
        let Ok(names) = self.index.names() else {
            return Vec::new();
        };
        names
            .into_iter()
            .map(|name| {
                let mut detail = String::from("Symfony configuration root");
                if let Ok(roots) = self.index.roots(&name)
                    && let Some(first) = roots.first()
                    && !first.class.is_empty()
                {
                    detail.push_str(" · ");
                    detail.push_str(&first.class);
                }
                item(name, CompletionItemKind::PROPERTY, detail)
            })
            .collect()
    }

    fn yaml_items(&self, request: &CompletionRequest) -> Vec<protocol::CompletionItem> {
        let (Some(offset), Some(line_index)) = (request_offset(request), request.line_index())
        else {
            return Vec::new();
        };
        let source = request.source();
        let Some(cursor) = cursor_at(source, offset as usize) else {
            return Vec::new();
        };
        let mut items = match &cursor.position {
            Position::Key {
                siblings, complete, ..
            } if cursor.path.is_empty() => {
                let mut items = self.root_items();
                items.extend(
                    BUILT_IN_KEYS
                        .iter()
                        .map(|(name, detail)| item(*name, CompletionItemKind::KEYWORD, *detail)),
                );
                items.retain(|item| !siblings.contains(&item.label));
                if !complete {
                    for item in &mut items {
                        item.insert_text = format!("{}:", item.label);
                    }
                }
                items
            }
            _ => self.option_items(&cursor),
        };
        // The range covers the quotes around the word, which editors compare
        // with the filter text.
        let quote = source[cursor.range]
            .chars()
            .next()
            .filter(|char| matches!(char, '"' | '\''));
        let range = protocol_range(cursor.range, line_index);
        for item in &mut items {
            let text = std::mem::take(&mut item.insert_text);
            let text = if text.is_empty() {
                item.label.clone()
            } else {
                text
            };
            item.text_edit = Some(text_edit(range, text));
            if let Some(quote) = quote {
                item.filter_text = format!("{quote}{}", item.label.trim_matches(['"', '\'']));
            }
        }
        items
    }

    fn option_items(&self, cursor: &Cursor) -> Vec<protocol::CompletionItem> {
        let Some(Some(root)) = cursor.path.first() else {
            return Vec::new();
        };
        let Ok(options) = self.index.options(root) else {
            return Vec::new();
        };
        let Some(parent) = options.find(&cursor.path) else {
            return Vec::new();
        };
        let Position::Key {
            siblings,
            complete,
            item,
        } = &cursor.position
        else {
            return self.value_items(parent.option);
        };
        let mut items: Vec<_> = parent
            .children()
            .filter(|child| !siblings.iter().any(|key| same_key(key, child.name())))
            .map(|child| self.key_item(child, *complete))
            .collect();
        if *item {
            items.extend(self.value_items(parent.option));
        }
        items
    }

    fn key_item(&self, option: &ConfigOption, complete: bool) -> protocol::CompletionItem {
        let mut detail = option.kind.as_str().to_owned();
        if option.required {
            detail.push_str(" · required");
        }
        if let Some(default) = &option.default {
            detail.push_str(" · default ");
            detail.push_str(default.as_str());
        }
        let colon = match option.kind {
            _ if complete => "",
            NodeKind::Array => ":",
            _ => ": ",
        };
        let documentation = option_markdown(option, &option.yaml_values(self.php.as_ref()));
        protocol::CompletionItem {
            insert_text: format!("{}{colon}", option.name()),
            deprecated: option.deprecation.is_some(),
            // Deprecated options come last.
            sort_text: format!(
                "{}{}",
                i32::from(option.deprecation.is_some()),
                option.name()
            ),
            documentation: (!documentation.is_empty()).then(|| markdown(documentation)),
            ..item(option.name(), CompletionItemKind::PROPERTY, detail)
        }
    }

    fn value_items(&self, option: &ConfigOption) -> Vec<protocol::CompletionItem> {
        let default = match &option.default {
            Some(OptionDefault::Yaml(value)) => Some(value),
            _ => None,
        };
        let mut values = option.yaml_values(self.php.as_ref());
        if values.is_empty()
            && let Some(default) = default.filter(|value| !matches!(value.as_str(), "null" | "''"))
        {
            values.push(default.clone());
        }
        values
            .into_iter()
            .map(|value| {
                let is_default = Some(&value) == default;
                let mut detail = option.path.join(".");
                if is_default {
                    detail.push_str(" · default");
                }
                protocol::CompletionItem {
                    // The default comes first.
                    sort_text: format!("{}{value}", i32::from(!is_default)),
                    ..item(value, CompletionItemKind::VALUE, detail)
                }
            })
            .collect()
    }
}

/// Whether an option or one of a few values belongs at `offset`, so that the
/// general YAML tags and keywords do not fit.
pub(crate) fn completes_option(index: &Index, path: &str, source: &str, offset: usize) -> bool {
    if !is_config_file(path) {
        return false;
    }
    let Some(cursor) = cursor_at(source, offset) else {
        return false;
    };
    let Some(Some(root)) = cursor.path.first() else {
        return false;
    };
    let Ok(options) = index.options(root) else {
        return false;
    };
    options.find(&cursor.path).is_some_and(|found| {
        matches!(found.option.kind, NodeKind::Boolean | NodeKind::Enum)
            || (cursor.position != Position::Value && found.children().next().is_some())
    })
}

impl CompletionProvider for SymfonyConfigCompletionProvider {
    fn get_completions(
        &self,
        _ctx: &Context,
        request: &CompletionRequest,
    ) -> Vec<protocol::CompletionItem> {
        let Ok(path) = swlsp_uriutil::path(&request.params.text_document.uri) else {
            return Vec::new();
        };
        let mut items = if is_config_file(&path) {
            self.yaml_items(request)
        } else if !is_yaml_file(&path)
            && swlsp_uriutil::filepath::to_slash(&path).contains("/config/")
            && request
                .node
                .as_ref()
                .is_some_and(|node| swlsp_symfonyconfig::root_reference_at(node).is_some())
        {
            self.root_items()
        } else {
            Vec::new()
        };
        sort_completion_items(&mut items);
        items
    }

    fn trigger_characters(&self) -> Vec<String> {
        strings(&["'", "\""])
    }
}
