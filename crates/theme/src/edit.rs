//! Adds a field to the `config.fields` of a `theme.json`.

use serde_json::Value;
use swlsp_parser_json::syntax::{JSON_ARRAY, JSON_OBJECT, JSON_STRING};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};

use crate::json::{
    boolean_value, integer_value, pair_key, pair_value, pairs, property, root_value, string_value,
};

const DEFAULT_INDENT: &str = "    ";

/// A field for an SCSS variable.
#[derive(Clone, Debug, PartialEq)]
pub struct NewThemeField {
    /// The variable without its `$`.
    pub key: String,
    /// The `type`, such as `color`.
    pub kind: String,
    pub value: Value,
}

/// The edit of a `theme.json` that adds `field`, written like the fields it
/// already has: next to the last one of the same type, in its block.
///
/// `None` when the document is no valid JSON, has a field of that name, or
/// holds something else where the fields belong.
pub fn add_theme_field(source: &str, field: &NewThemeField) -> Option<(TextRange, String)> {
    // The parser recovers from errors; an edit of a broken file could land in
    // the wrong object.
    serde_json::from_str::<Value>(source).ok()?;
    let root = root_value(&swlsp_parser_json::parse(source).tree.root())
        .filter(|root| root.kind() == JSON_OBJECT)?;
    let style = Style::of(source, &root);
    let entry = |key: &str, value: Json| (key.to_owned(), value);

    let Some(config) = property(&root, "config") else {
        let fields = Json::Object(vec![entry(&field.key, new_field(field, None))]);
        let config = Json::Object(vec![entry("fields", fields)]);
        return style.append(&root, None, &entry("config", config));
    };
    let Some(fields) = property(&config, "fields") else {
        let fields = Json::Object(vec![entry(&field.key, new_field(field, None))]);
        return style.append(&config, None, &entry("fields", fields));
    };
    if pairs(&fields)
        .filter_map(|pair| pair_key(&pair))
        .any(|key| string_value(&key).replace('_', "-") == field.key.replace('_', "-"))
    {
        return None;
    }
    let sibling = sibling(&fields, &field.kind);
    let value = new_field(field, sibling.as_ref().map(|(_, value)| (&fields, value)));
    style.append(
        &fields,
        sibling.map(|(pair, _)| pair),
        &entry(&field.key, value),
    )
}

/// The last field of type `kind`, or the last one that is a variable, with
/// its value.
fn sibling(fields: &SyntaxNode, kind: &str) -> Option<(SyntaxNode, SyntaxNode)> {
    let siblings: Vec<_> = pairs(fields)
        .filter_map(|pair| {
            let value = pair_value(&pair).filter(|value| value.kind() == JSON_OBJECT)?;
            Some((pair, value))
        })
        .collect();
    let is_variable = |value: &SyntaxNode| {
        property(value, "scss").and_then(|scss| boolean_value(&scss)) != Some(false)
    };
    let same_kind =
        |value: &SyntaxNode| property(value, "type").is_some_and(|own| string_value(&own) == kind);
    siblings
        .iter()
        .rfind(|(_, value)| is_variable(value) && same_kind(value))
        .or_else(|| siblings.iter().rfind(|(_, value)| is_variable(value)))
        .cloned()
}

/// The value of the new field. It appears in the theme manager where its
/// `sibling` does, as the last one there.
fn new_field(field: &NewThemeField, sibling: Option<(&SyntaxNode, &SyntaxNode)>) -> Json {
    let mut entries = Vec::new();
    // Labels in theme.json are deprecated in favor of snippets, so only a
    // theme that has them gets one.
    if let Some(label) = sibling
        .and_then(|(_, sibling)| property(sibling, "label"))
        .and_then(|label| new_label(&label, &field.key))
    {
        entries.push(("label".to_owned(), label));
    }
    entries.push(("type".to_owned(), Json::Value(field.kind.as_str().into())));
    entries.push(("value".to_owned(), Json::Value(field.value.clone())));
    entries.push(("editable".to_owned(), Json::Value(true.into())));
    if let Some((fields, sibling)) = sibling {
        for name in ["tab", "block", "section"] {
            if let Some(place) = place(sibling, name) {
                entries.push((name.to_owned(), Json::Value(place.into())));
            }
        }
        if property(sibling, "order").is_some() {
            entries.push((
                "order".to_owned(),
                Json::Value(next_order(fields, sibling).into()),
            ));
        }
    }
    Json::Object(entries)
}

fn place(field: &SyntaxNode, name: &str) -> Option<String> {
    let value = property(field, name).filter(|value| value.kind() == JSON_STRING)?;
    serde_json::from_str(value.text().to_string().trim()).ok()
}

/// The label of a new field in the languages of the label next to it.
fn new_label(sibling: &SyntaxNode, key: &str) -> Option<Json> {
    let words = key.replace(['-', '_'], " ");
    let words = words.trim();
    let first = words.chars().next()?;
    let text: Value = format!("{}{}", first.to_uppercase(), &words[first.len_utf8()..]).into();
    if sibling.kind() == JSON_STRING {
        return Some(Json::Value(text));
    }
    let locales: Vec<_> = pairs(sibling)
        .filter_map(|pair| pair_key(&pair))
        .map(|locale| (string_value(&locale), Json::Value(text.clone())))
        .collect();
    (!locales.is_empty()).then_some(Json::Object(locales))
}

/// The order after every field shown beside `sibling`, in the steps the
/// theme uses.
fn next_order(fields: &SyntaxNode, sibling: &SyntaxNode) -> i64 {
    let places = |field: &SyntaxNode| ["tab", "block", "section"].map(|name| place(field, name));
    let own = places(sibling);
    let last = pairs(fields)
        .filter_map(|pair| pair_value(&pair))
        .filter(|field| places(field) == own)
        .filter_map(|field| integer_value(&property(&field, "order")?))
        .max()
        .unwrap_or(0);
    let step = [100, 10].into_iter().find(|step| last % step == 0);
    last.saturating_add(step.unwrap_or(1))
}

/// JSON to write, with its keys in order.
#[derive(Clone)]
enum Json {
    Value(Value),
    Object(Vec<(String, Json)>),
}

/// How a document is formatted.
struct Style<'a> {
    source: &'a str,
    /// One level of indentation.
    unit: &'a str,
    line_break: &'static str,
}

impl<'a> Style<'a> {
    fn of(source: &'a str, root: &SyntaxNode) -> Self {
        let unit = pairs(root)
            .next()
            .and_then(|pair| line_indent(source, &pair))
            .filter(|indent| !indent.is_empty())
            .unwrap_or(DEFAULT_INDENT);
        Self {
            source,
            unit,
            line_break: if source.contains("\r\n") {
                "\r\n"
            } else {
                "\n"
            },
        }
    }

    /// The edit that writes `entry` into `object` behind the pair `after`,
    /// or behind its last one.
    fn append(
        &self,
        object: &SyntaxNode,
        after: Option<SyntaxNode>,
        entry: &(String, Json),
    ) -> Option<(TextRange, String)> {
        // Fields on one line each stay so.
        let compact = after
            .as_ref()
            .and_then(pair_value)
            .is_some_and(|field| !field.text().to_string().trim().contains('\n'));
        if let Some(pair) = after.or_else(|| pairs(object).last()) {
            // A pair that does not start a line shares it with others.
            let indent = line_indent(self.source, &pair);
            let separator = indent.map_or_else(
                || " ".to_owned(),
                |indent| format!("{}{indent}", self.line_break),
            );
            let indent = indent.filter(|_| !compact);
            let end = pair.range_trimmed_trivia().end();
            return Some((
                TextRange::empty(end),
                format!(",{separator}{}", self.entry(entry, indent)),
            ));
        }
        // PHP writes an empty object as an empty array.
        let empty = object.kind() == JSON_OBJECT
            || (object.kind() == JSON_ARRAY && object.children().next().is_none());
        if !empty {
            return None;
        }
        let range = object.range_trimmed_trivia();
        let line_start = self.source[..usize::from(range.start())]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        let line = &self.source[line_start..];
        let indent = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
        let object = Json::Object(vec![(entry.0.clone(), entry.1.clone())]);
        Some((range, self.json(&object, Some(indent))))
    }

    /// `"key": value` at `indent`, or on one line without one.
    fn entry(&self, (key, value): &(String, Json), indent: Option<&str>) -> String {
        format!(
            "{}: {}",
            Value::from(key.as_str()),
            self.json(value, indent)
        )
    }

    fn json(&self, value: &Json, indent: Option<&str>) -> String {
        let entries = match value {
            Json::Value(value) => return value.to_string(),
            Json::Object(entries) => entries,
        };
        let Some(indent) = indent else {
            let entries: Vec<_> = entries
                .iter()
                .map(|entry| self.entry(entry, None))
                .collect();
            return format!("{{ {} }}", entries.join(", "));
        };
        let inner = format!("{indent}{}", self.unit);
        let entries: Vec<_> = entries
            .iter()
            .map(|entry| format!("{inner}{}", self.entry(entry, Some(&inner))))
            .collect();
        let line_break = self.line_break;
        format!(
            "{{{line_break}{}{line_break}{indent}}}",
            entries.join(&format!(",{line_break}"))
        )
    }
}

/// The indentation of `node` when it starts its line.
fn line_indent<'a>(source: &'a str, node: &SyntaxNode) -> Option<&'a str> {
    let before = &source[..usize::from(node.range_trimmed_trivia().start())];
    let indent = &before[before.rfind('\n')? + 1..];
    indent.trim().is_empty().then_some(indent)
}

#[cfg(test)]
#[path = "edit_tests.rs"]
mod tests;
