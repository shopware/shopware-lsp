//! What is typed at a position in a config file.

use swlsp_syntax::TextRange;

/// Keys from the root of a bundle downwards, `None` for an item of a list.
/// `when@env` is left out.
pub type KeyPath = Vec<Option<String>>;

/// What is being typed at a position in a config file.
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
    /// An entry of the PHP array at the path: a key whose arrow is still
    /// missing, or a value in a list.
    Entry {
        /// The keys of the array.
        siblings: Vec<String>,
    },
    /// The value at the path.
    Value,
    /// The name of a root as an argument, as in `extension('acme', [])`.
    Root,
}

/// Stands for the word in the copy of a document.
pub(crate) const PLACEHOLDER: &str = "swlsp_cursor";

/// The word around `offset`, with the quotes around it.
pub(crate) fn word_at(source: &str, offset: usize) -> (usize, usize) {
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
