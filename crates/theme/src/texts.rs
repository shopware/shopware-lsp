//! The deprecated `label` and `helpText` translations of a `theme.json`, and
//! the Administration snippets that replace them.
//!
//! The theme manager builds the key of a snippet from the place of a field:
//! `sw-theme.<theme>.<tab>.<block>.<section>.<field>.label`. This follows
//! Shopware's `ThemeConfigSnippetGenerator`, which its command
//! `theme:migrate-translations` uses.

use serde_json::Value;
use swlsp_parser_json::syntax::{JSON_ARRAY, JSON_OBJECT, JSON_STRING};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};

use crate::json::{pair_key, pair_value, pairs, property, root_value};

const DEFAULT_GROUP: &str = "default";
const SNIPPET_PREFIX: &str = "sw-theme";

/// The fields of Shopware's Storefront, which every theme inherits, by their
/// block, as Shopware 6.7 has them.
const STOREFRONT_FIELDS: [(&str, &[&str]); 5] = [
    (
        "themeColors",
        &[
            "sw-color-brand-primary",
            "sw-color-brand-secondary",
            "sw-border-color",
            "sw-background-color",
        ],
    ),
    (
        "statusColors",
        &[
            "sw-color-success",
            "sw-color-info",
            "sw-color-warning",
            "sw-color-danger",
        ],
    ),
    (
        "typography",
        &[
            "sw-font-family-base",
            "sw-text-color",
            "sw-font-family-headline",
            "sw-headline-color",
        ],
    ),
    (
        "eCommerce",
        &[
            "sw-color-price",
            "sw-color-buy-button",
            "sw-color-buy-button-text",
        ],
    ),
    (
        "media",
        &[
            "sw-logo-desktop",
            "sw-logo-tablet",
            "sw-logo-mobile",
            "sw-logo-share",
            "sw-logo-favicon",
        ],
    ),
];

/// Where the theme manager shows a field. `None` is the default group.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Place {
    tab: Option<String>,
    block: Option<String>,
    section: Option<String>,
}

/// The fields of a theme and the themes it inherits from, in their order,
/// each with its place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThemePlaces(Vec<(String, Place)>);

impl ThemePlaces {
    /// Adds the fields of the Storefront, for a project without its files.
    pub fn extend_storefront(&mut self) {
        for (block, fields) in STOREFRONT_FIELDS {
            for field in fields {
                self.place(field).block = Some(block.to_owned());
            }
        }
    }

    /// Adds the fields of the theme with this `theme.json`. A group it names
    /// replaces the one of a field it inherits.
    pub fn extend(&mut self, source: &str) {
        let root = swlsp_parser_json::parse(source).tree.root();
        if let Some(config) = config(&root) {
            self.extend_config(&config);
        }
    }

    fn place(&mut self, field: &str) -> &mut Place {
        let index = match self.0.iter().position(|(known, _)| known == field) {
            Some(index) => index,
            None => {
                self.0.push((field.to_owned(), Place::default()));
                self.0.len() - 1
            }
        };
        &mut self.0[index].1
    }

    fn extend_config(&mut self, config: &SyntaxNode) {
        for (name, field) in entries(config, "fields") {
            if field.kind() != JSON_OBJECT {
                continue;
            }
            let place = self.place(&name);
            for (key, group) in [
                ("tab", &mut place.tab),
                ("block", &mut place.block),
                ("section", &mut place.section),
            ] {
                if let Some(value) = property(&field, key) {
                    *group = text(&value);
                }
            }
        }
    }
}

/// The names of the themes this one inherits its fields from, `Storefront`
/// when it names none.
pub fn config_inheritance(source: &str) -> Vec<String> {
    let root = swlsp_parser_json::parse(source).tree.root();
    let names: Vec<String> = root_value(&root)
        .and_then(|root| property(&root, "configInheritance"))
        .into_iter()
        .flat_map(|names| names.children())
        .filter_map(|name| text(&name))
        .map(|name| name.trim_start_matches('@').to_owned())
        .collect();
    if names.is_empty() {
        vec!["Storefront".to_owned()]
    } else {
        names
    }
}

/// Snippets of one language, nested as in a snippet file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Snippets {
    Text(String),
    Object(Vec<(String, Snippets)>),
}

impl Snippets {
    fn insert(&mut self, mut path: std::vec::IntoIter<&str>, value: &str) {
        let Some(key) = path.next() else {
            *self = Self::Text(value.to_owned());
            return;
        };
        if let Self::Text(_) = self {
            *self = Self::Object(Vec::new());
        }
        let Self::Object(entries) = self else {
            return;
        };
        let index = match entries.iter().position(|(known, _)| known == key) {
            Some(index) => index,
            None => {
                entries.push((key.to_owned(), Self::Object(Vec::new())));
                entries.len() - 1
            }
        };
        entries[index].1.insert(path, value);
    }

    /// The content of a snippet file, formatted as Shopware does.
    pub fn to_json(&self) -> String {
        let mut result = String::new();
        self.write(&mut result, "\n");
        result.push('\n');
        result
    }

    fn write(&self, result: &mut String, line: &str) {
        let entries = match self {
            Self::Text(text) => {
                result.push_str(&Value::from(text.as_str()).to_string());
                return;
            }
            Self::Object(entries) => entries,
        };
        result.push('{');
        let inner = format!("{line}    ");
        for (index, (key, value)) in entries.iter().enumerate() {
            if index > 0 {
                result.push(',');
            }
            result.push_str(&format!("{inner}{}: ", Value::from(key.as_str())));
            value.write(result, &inner);
        }
        result.push_str(line);
        result.push('}');
    }

    /// Whether every text has a place in the snippet file `existing`: it has
    /// objects where this has them.
    pub fn fit_into(&self, existing: &Value) -> bool {
        match (self, existing) {
            (Self::Text(_), existing) => !existing.is_object(),
            (Self::Object(entries), Value::Object(existing)) => entries.iter().all(|(key, own)| {
                existing
                    .get(key)
                    .is_none_or(|existing| own.fit_into(existing))
            }),
            (Self::Object(_), _) => false,
        }
    }
}

/// The deprecated texts of a `theme.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeTexts {
    /// The snippets that replace them, by locale (`en-GB`).
    pub snippets: Vec<(String, Snippets)>,
    /// The keys of the `label` and `helpText` properties, in source order.
    pub keys: Vec<TextRange>,
    /// What to delete from the file to remove those properties.
    pub removals: Vec<TextRange>,
}

/// The texts in the `theme.json` of the theme `name` that have a snippet key,
/// given the fields the theme inherits. `None` when there are none or the
/// document is no valid JSON.
///
/// Shopware shows no block or section without a field, so the label of one
/// has no key and is left out.
pub fn theme_texts(source: &str, name: &str, inherited: &ThemePlaces) -> Option<ThemeTexts> {
    if !source.contains("\"label\"") && !source.contains("\"helpText\"") {
        return None;
    }
    serde_json::from_str::<Value>(source).ok()?;
    let root = swlsp_parser_json::parse(source).tree.root();
    let config = config(&root)?;
    let mut places = inherited.clone();
    places.extend_config(&config);
    let mut texts = Texts {
        name,
        snippets: Vec::new(),
        pairs: Vec::new(),
    };

    for (tab, group) in entries(&config, "tabs") {
        texts.take(&group, "label", &[&tab]);
    }
    let blocks = entries(&config, "blocks");
    let sections = entries(&config, "sections");
    let fields = entries(&config, "fields");
    let find = |groups: &[(String, SyntaxNode)], name: &str| {
        groups
            .iter()
            .rfind(|(known, _)| known == name)
            .map(|(_, group)| group.clone())
    };
    for (field, place) in &places.0 {
        let group = |name: &Option<String>| name.clone().unwrap_or(DEFAULT_GROUP.to_owned());
        let (tab, block, section) = (
            group(&place.tab),
            group(&place.block),
            group(&place.section),
        );
        if let Some(group) = find(&blocks, &block) {
            texts.take(&group, "label", &[&tab, &block]);
        }
        if let Some(group) = find(&sections, &section) {
            texts.take(&group, "label", &[&tab, &block, &section]);
        }
        let Some(own) = find(&fields, field) else {
            continue;
        };
        let path = [tab.as_str(), &block, &section, field];
        texts.take(&own, "label", &path);
        texts.take(&own, "helpText", &path);
        for (index, option) in options(&own) {
            texts.take(&option, "label", &[&tab, &block, &section, field, &index]);
        }
    }
    if texts.pairs.is_empty() {
        return None;
    }
    let mut keys: Vec<TextRange> = texts
        .pairs
        .iter()
        .filter_map(|pair| Some(pair_key(pair)?.range_trimmed_trivia()))
        .collect();
    keys.sort_by_key(|key| key.start());
    Some(ThemeTexts {
        snippets: texts.snippets,
        keys,
        removals: removals(&texts.pairs),
    })
}

struct Texts<'a> {
    name: &'a str,
    snippets: Vec<(String, Snippets)>,
    /// The properties taken, each once.
    pairs: Vec<SyntaxNode>,
}

impl Texts<'_> {
    /// Takes the translations in the property `property` of `owner`, which
    /// is at `place`. One that Shopware would not read as a whole stays.
    fn take(&mut self, owner: &SyntaxNode, property: &str, place: &[&str]) {
        let Some((pair, translations)) = pairs(owner).find_map(|pair| {
            let is_property = text(&pair_key(&pair)?).as_deref() == Some(property);
            let value = pair_value(&pair)?;
            (is_property && value.kind() == JSON_OBJECT).then_some((pair, value))
        }) else {
            return;
        };
        let translations: Option<Vec<(String, String)>> = pairs(&translations)
            .map(|pair| {
                let locale = text(&pair_key(&pair)?).filter(|locale| is_locale(locale))?;
                Some((locale, text(&pair_value(&pair)?)?))
            })
            .collect();
        let Some(translations) = translations else {
            return;
        };
        // A dot in a name is a level of its own, as in every snippet key.
        let path = [place, &[property]].concat().join(".");
        for (locale, value) in translations {
            let index = match self.snippets.iter().position(|(known, _)| *known == locale) {
                Some(index) => index,
                None => {
                    self.snippets.push((locale, Snippets::Object(Vec::new())));
                    self.snippets.len() - 1
                }
            };
            let path: Vec<&str> = [SNIPPET_PREFIX, self.name]
                .into_iter()
                .chain(path.split('.'))
                .collect();
            self.snippets[index].1.insert(path.into_iter(), &value);
        }
        if !self.pairs.contains(&pair) {
            self.pairs.push(pair);
        }
    }
}

/// The ranges that remove `removed` from their objects, commas included.
fn removals(removed: &[SyntaxNode]) -> Vec<TextRange> {
    let mut owners: Vec<SyntaxNode> = Vec::new();
    for owner in removed.iter().filter_map(SyntaxNode::parent) {
        if !owners.contains(&owner) {
            owners.push(owner);
        }
    }
    let mut result = Vec::new();
    for owner in owners {
        let pairs: Vec<SyntaxNode> = pairs(&owner).collect();
        let mut index = 0;
        while index < pairs.len() {
            let run = pairs[index..]
                .iter()
                .take_while(|pair| removed.contains(pair))
                .count();
            if run == 0 {
                index += 1;
                continue;
            }
            let range = |index: usize| pairs[index].range_trimmed_trivia();
            let next = index + run;
            result.push(if next < pairs.len() {
                TextRange::new(range(index).start(), range(next).start())
            } else if index > 0 {
                TextRange::new(range(index - 1).end(), range(next - 1).end())
            } else {
                // Nothing is left between the braces.
                let object = owner.range_trimmed_trivia();
                TextRange::new(object.start() + ONE, object.end() - ONE)
            });
            index = next;
        }
    }
    result.sort_by_key(|range| range.start());
    result
}

const ONE: swlsp_syntax::TextSize = swlsp_syntax::TextSize::new(1);

fn config(root: &SyntaxNode) -> Option<SyntaxNode> {
    property(&root_value(root)?, "config").filter(|config| config.kind() == JSON_OBJECT)
}

/// The pairs of the object `name` in `config`.
fn entries(config: &SyntaxNode, name: &str) -> Vec<(String, SyntaxNode)> {
    property(config, name)
        .iter()
        .flat_map(pairs)
        .filter_map(|pair| Some((text(&pair_key(&pair)?)?, pair_value(&pair)?)))
        .collect()
}

/// The choices of a select field with their index.
fn options(field: &SyntaxNode) -> Vec<(String, SyntaxNode)> {
    let Some(custom) = property(field, "custom") else {
        return Vec::new();
    };
    match property(&custom, "options") {
        Some(options) if options.kind() == JSON_ARRAY => options
            .children()
            .enumerate()
            .map(|(index, option)| (index.to_string(), option))
            .collect(),
        Some(_) => entries(&custom, "options"),
        None => Vec::new(),
    }
}

/// The text a JSON string stands for.
fn text(node: &SyntaxNode) -> Option<String> {
    (node.kind() == JSON_STRING)
        .then(|| serde_json::from_str(node.text().to_string().trim()).ok())?
}

/// Whether Shopware takes `name` for a locale: a language with an optional
/// script and region (`de-DE`, `zh-Hant-TW`).
fn is_locale(name: &str) -> bool {
    let mut parts = name.split(['-', '_']).peekable();
    let is_language = parts.next().is_some_and(|language| {
        language.len() == 2 && language.bytes().all(|byte| byte.is_ascii_lowercase())
    });
    parts.next_if(|script| {
        let bytes = script.as_bytes();
        bytes.len() == 4
            && bytes[0].is_ascii_uppercase()
            && bytes[1..].iter().all(u8::is_ascii_lowercase)
    });
    parts.next_if(|region| {
        let bytes = region.as_bytes();
        (bytes.len() == 2 && bytes.iter().all(u8::is_ascii_uppercase))
            || (bytes.len() == 3 && bytes.iter().all(u8::is_ascii_digit))
    });
    is_language && parts.next().is_none()
}

#[cfg(test)]
#[path = "texts_tests.rs"]
mod tests;
