//! Compact lexer output. Every byte belongs to exactly one lexeme, so the
//! previous end offset also gives the next start, including for trivia.

use std::fmt;
use std::ops::Range;

use rowan::{TextRange, TextSize};

use crate::Kind;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Lexeme {
    pub(crate) kind: Kind,
    end: u32,
}

const _: () = assert!(size_of::<Lexeme>() == 8);

/// A lossless token stream over one source snapshot. Only the stream borrows
/// the source. Individual [`Token`] views are materialized on demand.
#[derive(Debug, Default)]
pub struct Tokens<'a> {
    pub(crate) source: &'a str,
    entries: Vec<Lexeme>,
}

impl<'a> Tokens<'a> {
    pub fn with_capacity(source: &'a str, capacity: usize) -> Self {
        Self {
            source,
            entries: Vec::with_capacity(capacity),
        }
    }

    pub(crate) fn from_buffer(source: &'a str, mut entries: Vec<Lexeme>) -> Self {
        entries.clear();
        Self { source, entries }
    }

    pub(crate) fn into_buffer(mut self) -> Vec<Lexeme> {
        self.entries.clear();
        self.entries
    }

    #[inline]
    pub(crate) fn entries_slice(&self) -> &[Lexeme] {
        &self.entries
    }

    /// Starts a new stream, reusing the existing allocation.
    pub fn reset(&mut self, source: &'a str, capacity: usize) {
        self.source = source;
        self.entries.clear();
        self.entries.reserve(capacity);
    }

    pub fn capacity(&self) -> usize {
        self.entries.capacity()
    }

    /// Appends the bytes from the previous boundary up to `end`.
    #[inline]
    pub fn push(&mut self, kind: Kind, end: usize) {
        debug_assert!(self.source.is_char_boundary(end));
        debug_assert!(end > self.entries.last().map_or(0, |entry| entry.end as usize));
        self.entries.push(Lexeme {
            kind,
            end: end as u32,
        });
    }

    /// Appends a token without text where the source lacks one, so that the
    /// parser finds the structure around it closed. Never the first token.
    pub fn push_missing(&mut self, kind: Kind) {
        if let Some(previous) = self.entries.last() {
            let end = previous.end;
            self.entries.push(Lexeme { kind, end });
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[inline]
    pub(crate) fn kind(&self, index: usize) -> Option<Kind> {
        self.entries.get(index).map(|entry| entry.kind)
    }

    #[inline]
    pub(crate) fn kinds_from(&self, index: usize) -> impl Iterator<Item = Kind> {
        self.entries[index..].iter().map(|entry| entry.kind)
    }

    #[inline]
    fn boundary(&self, index: usize) -> u32 {
        if index == 0 {
            0
        } else {
            self.entries[index - 1].end
        }
    }

    #[inline]
    pub(crate) fn text(&self, start: usize, end: usize) -> &'a str {
        &self.source[self.boundary(start) as usize..self.boundary(end) as usize]
    }

    #[inline]
    pub fn get(&self, index: usize) -> Option<Token<'a>> {
        let entry = self.entries.get(index)?;
        Some(self.view(index, entry))
    }

    #[inline]
    fn view(&self, index: usize, entry: &Lexeme) -> Token<'a> {
        let start = self.boundary(index);
        Token {
            kind: entry.kind,
            start,
            text: &self.source[start as usize..entry.end as usize],
        }
    }

    pub fn last(&self) -> Option<Token<'a>> {
        self.iter().next_back()
    }

    #[inline]
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = Token<'a>> + ExactSizeIterator {
        self.range(0..self.len())
    }

    /// Iterates a range of token indices. Slice before constructing views so
    /// lookahead never has to materialize the tokens before the cursor.
    #[inline]
    pub fn range(
        &self,
        indices: Range<usize>,
    ) -> impl DoubleEndedIterator<Item = Token<'a>> + ExactSizeIterator {
        let start = indices.start;
        self.entries[indices]
            .iter()
            .enumerate()
            .map(move |(offset, entry)| self.view(start + offset, entry))
    }
}

/// One lexeme. The text borrows the source being parsed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Token<'a> {
    pub kind: Kind,
    pub start: u32,
    pub text: &'a str,
}

impl Token<'_> {
    #[inline]
    pub fn end(&self) -> u32 {
        self.start + self.text.len() as u32
    }

    #[inline]
    pub fn range(&self) -> TextRange {
        TextRange::new(TextSize::from(self.start), TextSize::from(self.end()))
    }
}

impl fmt::Debug for Token<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:?}@{}..{} {:?}",
            self.kind,
            self.start,
            self.end(),
            self.text
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_reuses_storage_and_restarts_offsets_for_the_new_source() {
        let mut tokens = Tokens::with_capacity("old", 4);
        tokens.push(Kind(1), 3);
        let allocation = tokens.entries.as_ptr();
        tokens.reset("øβ!", 3);
        tokens.push(Kind(2), 2);
        tokens.push(Kind(2), 4);
        tokens.push(Kind(3), 5);
        assert_eq!(tokens.entries.as_ptr(), allocation);
        assert_eq!(tokens.get(0).unwrap().text, "ø");
        assert_eq!(tokens.text(0, 2), "øβ");
        assert_eq!(tokens.get(3), None);
        let reversed: Vec<_> = tokens
            .range(1..3)
            .rev()
            .map(|t| (t.start, t.text))
            .collect();
        assert_eq!(reversed, [(4, "!"), (2, "β")]);
    }
}
