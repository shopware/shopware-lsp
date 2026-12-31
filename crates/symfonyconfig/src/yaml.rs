//! Keys and values of options in YAML config files.

use swlsp_parser_yaml::query as yaml;
use swlsp_parser_yaml::syntax::{YAML_PAIR, YAML_SCALAR, YAML_SEQUENCE_ITEM};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};
use swlsp_textutil::lowercase;
use swlsp_uriutil::filepath;

/// Keys from the root of a bundle downwards, `None` for an item of a list.
/// `when@env` is left out.
pub type KeyPath = Vec<Option<String>>;

/// Whether `path` (or URI) is a YAML file below a `config` directory.
pub fn is_config_file(path: &str) -> bool {
    filepath::to_slash(path).contains("/config/")
        && matches!(lowercase(filepath::ext(path)).as_str(), ".yaml" | ".yml")
}

/// The option key at `node`: its keys, its own included, and its range
/// without quotes.
pub fn option_key_at(node: &SyntaxNode) -> Option<(KeyPath, TextRange)> {
    let key = node
        .ancestors()
        .find(|current| current.kind() == YAML_SCALAR)?;
    let pair = key.parent().filter(|parent| parent.kind() == YAML_PAIR)?;
    if yaml::pair_key(&pair).as_ref() != Some(&key) {
        return None;
    }
    let keys = keys_to(&pair);
    (!keys.is_empty()).then(|| (keys, unquoted(&key)))
}

/// The keys of `node` and what it lies in.
fn keys_to(node: &SyntaxNode) -> KeyPath {
    let mut keys: KeyPath = node
        .ancestors()
        .filter_map(|current| match current.kind() {
            YAML_PAIR => Some(yaml::pair_key(&current).map(|key| yaml::scalar_value(&key))),
            YAML_SEQUENCE_ITEM => Some(None),
            _ => None,
        })
        .collect();
    keys.reverse();
    if keys
        .first()
        .is_some_and(|key| key.as_ref().is_some_and(|key| key.starts_with("when@")))
    {
        keys.remove(0);
    }
    keys
}

fn unquoted(scalar: &SyntaxNode) -> TextRange {
    let range = scalar.range_trimmed_trivia();
    let text = yaml::raw_text(scalar);
    if text.len() >= 2 && text.starts_with(['"', '\'']) && text.ends_with(['"', '\'']) {
        let quote = TextSize::from(1);
        return TextRange::new(range.start() + quote, range.end() - quote);
    }
    range
}

/// What is being typed at a position in a YAML file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub position: Position,
    /// The keys that lead to the mapping, list or value.
    pub path: KeyPath,
    /// What is typed so far and what follows it, with its quotes.
    pub range: TextRange,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Position {
    /// A key of the mapping at the path.
    Key {
        /// The other keys of the mapping.
        siblings: Vec<String>,
        /// Whether a colon follows.
        complete: bool,
        /// Whether this starts an item of a list, which can be a value too.
        /// The path ends with that item.
        item: bool,
    },
    /// The value at the path.
    Value,
}

const PLACEHOLDER: &str = "swlsp_cursor";

/// Finds what is typed at `offset`. A key without its colon, or nothing at
/// all on the line, has no place in the tree of the document yet. So the word
/// is completed to a key or value in a copy, and the tree of that tells where
/// it belongs.
pub fn cursor_at(source: &str, offset: usize) -> Option<Cursor> {
    if !source.is_char_boundary(offset) {
        return None;
    }
    let (start, end) = word_at(source, offset);
    let line = source[..start].rfind('\n').map_or(0, |index| index + 1);
    let before = source[line..start].trim_end();
    let after = source[end..].trim_start_matches([' ', '\t']);
    let complete = after
        .strip_prefix(':')
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace));
    let value = before.ends_with(':') && !complete;
    let suffix = if value || complete { "" } else { ": " };
    let copy = [&source[..start], PLACEHOLDER, suffix, &source[end..]].concat();
    let scalar = swlsp_parser_yaml::parse(&copy)
        .root()
        .node_at(TextSize::from(start as u32))?
        .ancestors()
        .find(|node| node.kind() == YAML_SCALAR)
        .filter(|scalar| yaml::scalar_value(scalar) == PLACEHOLDER)?;
    let parent = scalar.parent()?;
    let is_key = parent.kind() == YAML_PAIR && yaml::pair_key(&parent).as_ref() == Some(&scalar);
    if is_key == value {
        return None;
    }
    let range = TextRange::new(TextSize::from(start as u32), TextSize::from(end as u32));
    if value {
        return Some(Cursor {
            position: Position::Value,
            path: keys_to(&parent),
            range,
        });
    }
    let mapping = parent.parent()?;
    let siblings: Vec<String> = yaml::pairs(&mapping)
        .filter(|pair| *pair != parent)
        .filter_map(|pair| yaml::pair_key(&pair))
        .map(|key| yaml::scalar_value(&key))
        .collect();
    let owner = mapping.parent()?;
    Some(Cursor {
        path: keys_to(&owner),
        position: Position::Key {
            item: owner.kind() == YAML_SEQUENCE_ITEM && siblings.is_empty() && !complete,
            siblings,
            complete,
        },
        range,
    })
}

/// The word around `offset`, with the quotes around it.
fn word_at(source: &str, offset: usize) -> (usize, usize) {
    let part = |char: char| {
        !char.is_whitespace() && !matches!(char, '"' | '\'' | ',' | '[' | ']' | '{' | '}' | ':')
    };
    let mut start = source[..offset]
        .rfind(|char| !part(char))
        .map_or(0, |index| {
            index + source[index..].chars().next().map_or(1, char::len_utf8)
        });
    let mut end = source[offset..]
        .find(|char| !part(char))
        .map_or(source.len(), |index| offset + index);
    if let Some(quote) = source[..start]
        .chars()
        .next_back()
        .filter(|char| matches!(char, '"' | '\''))
    {
        start -= 1;
        if source[end..].starts_with(quote) {
            end += 1;
        }
    }
    (start, end)
}
