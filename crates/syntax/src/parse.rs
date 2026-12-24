//! Language-agnostic event parser. Token and node events go straight to
//! rowan's builder. Checkpoints let a grammar choose a node kind after its
//! children and wrap completed nodes without buffering a second event stream.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::sync::Arc;

use rowan::{Checkpoint, GreenNode, GreenNodeBuilder, NodeCache, SyntaxKind, TextRange};

use crate::tokens::Lexeme;
pub use crate::tokens::{Token, Tokens};
use crate::{Kind, Tree};

const NODE_CACHE_MAX_PARSES: usize = 128;
const NODE_CACHE_MAX_TOKENS: usize = 262_144;
const TOKENS_POOL_MAX_CAPACITY: usize = 65_536;

#[derive(Default)]
struct CachedNodes {
    cache: NodeCache,
    parses: usize,
    tokens: usize,
}

impl CachedNodes {
    fn clear(&mut self) {
        self.cache = NodeCache::default();
        self.parses = 0;
        self.tokens = 0;
    }
}

thread_local! {
    static NODE_CACHE: RefCell<CachedNodes> = RefCell::new(CachedNodes::default());
    static TOKENS_POOL: Cell<Vec<Lexeme>> = const { Cell::new(Vec::new()) };
}

/// Releases thread-local parser caches (`rowan::NodeCache` and reusable token
/// storage) on the calling thread.
pub fn clear_parser_caches() {
    let _ = NODE_CACHE.try_with(|cell| {
        if let Ok(mut cached) = cell.try_borrow_mut() {
            cached.clear();
        }
    });
    let _ = TOKENS_POOL.try_with(|cell| {
        cell.set(Vec::new());
    });
}

/// Lexes and parses `source` using bounded thread-local token storage and
/// `rowan::NodeCache` reuse.
pub fn parse_green_cached<'a>(
    source: &'a str,
    config: Config,
    lex: impl FnOnce(&'a str, &mut Tokens<'a>),
    parse: impl FnOnce(&mut Parser<'_>),
) -> (GreenNode, Vec<ParseError>) {
    let buffer = TOKENS_POOL.with(Cell::take);
    let mut tokens = Tokens::from_buffer(source, buffer);
    lex(source, &mut tokens);
    let token_count = tokens.len();

    let (green, errors, buffer) = NODE_CACHE.with(|cell| {
        if let Ok(mut cached) = cell.try_borrow_mut() {
            if cached.parses >= NODE_CACHE_MAX_PARSES || cached.tokens >= NODE_CACHE_MAX_TOKENS {
                cached.clear();
            }
            let mut parser = Parser::with_cache(tokens, config, &mut cached.cache);
            parse(&mut parser);
            let result = parser.finish_green_into_buffer();
            cached.parses += 1;
            cached.tokens += token_count;
            if cached.tokens >= NODE_CACHE_MAX_TOKENS {
                cached.clear();
            }
            result
        } else {
            let mut parser = Parser::new(tokens, config);
            parse(&mut parser);
            parser.finish_green_into_buffer()
        }
    });

    if buffer.capacity() <= TOKENS_POOL_MAX_CAPACITY {
        TOKENS_POOL.with(|cell| cell.set(buffer));
    }
    (green, errors)
}

#[cfg(test)]
pub mod tests;

/// A parse diagnostic. `found == Kind::NONE` means end of file.
#[derive(Clone, PartialEq, Eq)]
pub struct ParseError {
    pub range: TextRange,
    pub found: Kind,
    pub expected: String,
}

impl ParseError {
    pub fn message(&self) -> String {
        if self.found != Kind::NONE {
            format!(
                "expected {} but found {}",
                self.expected,
                self.found.token_text()
            )
        } else {
            format!("expected {} but reached end of file", self.expected)
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "error at {}..{}: {}",
            u32::from(self.range.start()),
            u32::from(self.range.end()),
            self.message()
        )
    }
}

impl fmt::Debug for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// Builder for a [`ParseError`]; range and found kind default to the current
/// token (or the last token at EOF).
#[derive(Clone, Debug)]
pub struct ErrorBuilder {
    range: Option<TextRange>,
    found: Option<Kind>,
    expected: String,
}

impl ErrorBuilder {
    pub fn new(expected: impl Into<String>) -> Self {
        Self {
            range: None,
            found: None,
            expected: expected.into(),
        }
    }

    /// Pins range and found kind to an already-consumed token.
    pub fn at_token(mut self, token: &Token<'_>) -> Self {
        self.range = Some(token.range());
        self.found = Some(token.kind);
        self
    }

    /// Pins only the range.
    pub fn at_range(mut self, range: TextRange) -> Self {
        self.range = Some(range);
        self
    }
}

/// Language configuration for a [`Parser`].
#[derive(Clone, Copy)]
pub struct Config {
    /// Document node, including any trailing trivia at EOF.
    pub root_kind: Kind,
    /// Tokens that can begin a new top-level element; always a sync point.
    pub general_recovery_set: &'static [Kind],
    /// Node kind wrapping skipped garbage.
    pub error_kind: Kind,
}

/// Lookahead entry for [`Parser::at_following_content`].
#[derive(Clone, Copy)]
pub struct FollowingContent<'s> {
    pub kind: Kind,
    pub text: Option<&'s str>,
}

/// An open node marker. Must be completed with [`Parser::complete`].
#[derive(Debug)]
#[must_use = "markers must be completed"]
pub struct Marker {
    checkpoint: Checkpoint,
    #[cfg(debug_assertions)]
    depth: usize,
}

/// A completed node that may be wrapped later with [`Parser::precede`].
#[derive(Clone, Copy, Debug)]
pub struct CompletedMarker {
    checkpoint: Checkpoint,
}

/// The event-based parser engine.
pub struct Parser<'a> {
    tokens: Tokens<'a>,
    cursor: Cell<usize>,
    /// Lookahead skips trivia, but only consumption attaches it to the tree.
    emitted: usize,
    builder: GreenNodeBuilder<'a>,
    errors: Vec<ParseError>,
    config: Config,
    trivia: &'static [bool],
    #[cfg(debug_assertions)]
    depth: usize,
}

impl<'a> Parser<'a> {
    pub fn new(tokens: Tokens<'a>, config: Config) -> Self {
        Self::from_builder(tokens, config, GreenNodeBuilder::new())
    }

    pub fn with_cache(tokens: Tokens<'a>, config: Config, cache: &'a mut NodeCache) -> Self {
        Self::from_builder(tokens, config, GreenNodeBuilder::with_cache(cache))
    }

    fn from_builder(tokens: Tokens<'a>, config: Config, mut builder: GreenNodeBuilder<'a>) -> Self {
        builder.start_node(SyntaxKind(config.root_kind.0));
        Self {
            tokens,
            cursor: Cell::new(0),
            emitted: 0,
            builder,
            errors: Vec::new(),
            config,
            trivia: crate::kind::trivia_table(),
            #[cfg(debug_assertions)]
            depth: 0,
        }
    }

    #[inline]
    pub fn source(&self) -> &'a str {
        self.tokens.source
    }

    #[inline(always)]
    fn is_trivia(&self, kind: Kind) -> bool {
        self.trivia.get(kind.0 as usize).copied().unwrap_or(false)
    }

    #[inline]
    fn eat_trivia(&self) -> usize {
        let mut cursor = self.cursor.get();
        let entries = self.tokens.entries_slice();
        let trivia = self.trivia;
        while let Some(entry) = entries.get(cursor) {
            if !trivia.get(entry.kind.0 as usize).copied().unwrap_or(false) {
                break;
            }
            cursor += 1;
        }
        self.cursor.set(cursor);
        cursor
    }

    // -- peeking --------------------------------------------------------------

    /// Kind of the current non-trivia token, `None` at EOF.
    #[inline]
    pub fn peek(&self) -> Option<Kind> {
        let cursor = self.eat_trivia();
        self.tokens.kind(cursor)
    }

    /// The current non-trivia token, `None` at EOF.
    #[inline]
    pub fn peek_token(&self) -> Option<Token<'a>> {
        let cursor = self.eat_trivia();
        self.tokens.get(cursor)
    }

    /// Raw lookahead without skipping trivia between tokens.
    #[inline]
    pub fn peek_nth_token(&self, n: usize) -> Option<Token<'a>> {
        let cursor = self.eat_trivia();
        self.tokens.get(cursor + n)
    }

    /// Raw cursor position for progress checks.
    #[inline]
    pub fn get_pos(&self) -> usize {
        self.cursor.get()
    }

    /// Kind of the next non-trivia token after the current one.
    pub fn peek_next_non_trivia_kind(&self) -> Option<Kind> {
        self.remaining_kinds()
            .skip(1)
            .find(|kind| !self.is_trivia(*kind))
    }

    /// Next non-trivia token after the current one.
    pub fn peek_next_non_trivia_token(&self) -> Option<Token<'a>> {
        self.remaining_tokens()
            .skip(1)
            .find(|token| !self.is_trivia(token.kind))
    }

    /// Like [`Parser::remaining_tokens`] for lookahead that needs no text.
    #[inline]
    pub fn remaining_kinds(&self) -> impl Iterator<Item = Kind> {
        self.tokens.kinds_from(self.eat_trivia())
    }

    /// Raw tokens starting at the current non-trivia token.
    #[inline]
    pub fn remaining_tokens(&self) -> impl Iterator<Item = Token<'a>> {
        self.tokens.range(self.eat_trivia()..self.tokens.len())
    }

    // -- predicates -----------------------------------------------------------

    #[inline]
    pub fn at(&self, kind: Kind) -> bool {
        self.peek() == Some(kind)
    }

    #[inline]
    pub fn at_set(&self, set: &[Kind]) -> bool {
        self.peek().is_some_and(|kind| set.contains(&kind))
    }

    #[inline]
    pub fn at_end(&self) -> bool {
        self.peek().is_none()
    }

    /// Whether the next `set.len()` non-trivia kinds match `set` in order.
    /// Returns false when already at EOF.
    pub fn at_following(&self, set: &[Kind]) -> bool {
        let cursor = self.eat_trivia();
        if cursor == self.tokens.len() {
            return false;
        }
        let mut upcoming = self
            .tokens
            .kinds_from(cursor)
            .filter(|kind| !self.is_trivia(*kind));
        set.iter().all(|kind| upcoming.next() == Some(*kind))
    }

    /// Like [`Parser::at_following`] but optionally matching token text.
    pub fn at_following_content(&self, set: &[FollowingContent<'_>]) -> bool {
        let cursor = self.eat_trivia();
        if cursor == self.tokens.len() {
            return false;
        }
        let mut upcoming = self
            .tokens
            .range(cursor..self.tokens.len())
            .filter(|token| !self.is_trivia(token.kind));
        set.iter().all(|want| {
            upcoming.next().is_some_and(|token| {
                token.kind == want.kind && want.text.is_none_or(|text| token.text == text)
            })
        })
    }

    // -- consumption ----------------------------------------------------------

    /// Consumes the next non-trivia token under its lexer kind.
    ///
    /// # Panics
    /// At EOF; the grammar must check [`Parser::at_end`] first.
    pub fn bump(&mut self) -> Token<'a> {
        self.bump_token(None)
    }

    /// Consumes one token, recording it under a different kind.
    pub fn bump_as(&mut self, kind: Kind) -> Token<'a> {
        self.bump_token(Some(kind))
    }

    fn bump_token(&mut self, kind: Option<Kind>) -> Token<'a> {
        self.explicitly_consume_trivia();
        let mut token = self
            .tokens
            .get(self.emitted)
            .expect("parser: bump called at EOF");
        if let Some(kind) = kind {
            token.kind = kind;
        }
        self.builder.token(SyntaxKind(token.kind.0), token.text);
        self.emitted += 1;
        self.cursor.set(self.emitted);
        token
    }

    /// Consumes `n` raw tokens and fuses them into one tree token of `kind`.
    pub fn bump_next_n_as(&mut self, n: usize, kind: Kind) {
        assert!(n > 0, "parser: cannot fuse zero tokens");
        self.explicitly_consume_trivia();
        let start = self.emitted;
        let end = start + n;
        let text = self.tokens.text(start, end);
        self.builder.token(SyntaxKind(kind.0), text);
        self.emitted = end;
        self.cursor.set(end);
    }

    /// Forces pending trivia inside the currently open node.
    pub fn explicitly_consume_trivia(&mut self) {
        let cursor = self.eat_trivia();
        for token in self.tokens.range(self.emitted..cursor) {
            self.builder.token(SyntaxKind(token.kind.0), token.text);
        }
        self.emitted = cursor;
    }

    // -- markers --------------------------------------------------------------

    pub fn start(&mut self) -> Marker {
        self.open(self.builder.checkpoint())
    }

    fn open(&mut self, checkpoint: Checkpoint) -> Marker {
        #[cfg(debug_assertions)]
        {
            self.depth += 1;
        }
        Marker {
            checkpoint,
            #[cfg(debug_assertions)]
            depth: self.depth,
        }
    }

    pub fn complete(&mut self, marker: Marker, kind: Kind) -> CompletedMarker {
        let checkpoint = self.close(marker);
        self.builder.start_node_at(checkpoint, SyntaxKind(kind.0));
        self.builder.finish_node();
        CompletedMarker { checkpoint }
    }

    /// The completed node now occupies the slot of its first child. Reusing
    /// that checkpoint wraps the node and any following siblings.
    pub fn precede(&mut self, completed: CompletedMarker) -> Marker {
        self.open(completed.checkpoint)
    }

    /// Discards an open marker, leaving its children in the enclosing node.
    pub fn abandon(&mut self, marker: Marker) {
        self.close(marker);
    }

    fn close(&mut self, marker: Marker) -> Checkpoint {
        #[cfg(debug_assertions)]
        {
            assert_eq!(
                self.depth, marker.depth,
                "parser: inner markers must be closed before outer markers"
            );
            self.depth -= 1;
        }
        marker.checkpoint
    }

    // -- expect / recovery ----------------------------------------------------

    pub fn expect(&mut self, kind: Kind, recovery_set: &[Kind]) -> Option<Token<'a>> {
        if self.at(kind) {
            return Some(self.bump());
        }
        self.add_error(ErrorBuilder::new(kind.token_text()));
        self.recover_expect(&[kind], recovery_set)
    }

    pub fn expect_any(&mut self, kinds: &[Kind], recovery_set: &[Kind]) -> Option<Token<'a>> {
        if self.at_set(kinds) {
            return Some(self.bump());
        }
        let expected = kinds
            .iter()
            .map(|kind| kind.token_text())
            .collect::<Vec<_>>()
            .join(" or ");
        self.add_error(ErrorBuilder::new(expected));
        self.recover_expect(kinds, recovery_set)
    }

    pub fn recover(&mut self, recovery_set: &[Kind]) {
        self.recover_expect(&[], recovery_set);
    }

    fn at_sync_point(&self, recovery_set: &[Kind]) -> bool {
        self.at_end() || self.at_set(recovery_set) || self.at_set(self.config.general_recovery_set)
    }

    /// Skips garbage up to a sync point (wrapped in the error node), resyncing
    /// on one of `expected` if it appears.
    pub fn recover_expect(
        &mut self,
        expected: &[Kind],
        recovery_set: &[Kind],
    ) -> Option<Token<'a>> {
        if self.at_sync_point(recovery_set) {
            return None;
        }
        let marker = self.start();
        loop {
            self.bump();
            if !expected.is_empty() && self.at_set(expected) {
                self.complete(marker, self.config.error_kind);
                return Some(self.bump());
            }
            if self.at_sync_point(recovery_set) {
                self.complete(marker, self.config.error_kind);
                return None;
            }
        }
    }

    /// Records an error without consuming tokens.
    pub fn add_error(&mut self, builder: ErrorBuilder) {
        let ErrorBuilder {
            mut range,
            mut found,
            expected,
        } = builder;
        if range.is_none() || found.is_none() {
            match self.peek_token() {
                Some(current) => {
                    range = range.or(Some(current.range()));
                    found = found.or(Some(current.kind));
                }
                None => {
                    if range.is_none() {
                        range = Some(
                            self.tokens
                                .last()
                                .map(|token| token.range())
                                .unwrap_or_default(),
                        );
                    }
                }
            }
        }
        self.errors.push(ParseError {
            range: range.unwrap_or_default(),
            found: found.unwrap_or(Kind::NONE),
            expected,
        });
    }

    pub fn errors(&self) -> &[ParseError] {
        &self.errors
    }

    /// Completes the document and returns its lossless tree.
    pub fn finish(self) -> (Tree, Vec<ParseError>) {
        let source: Arc<str> = Arc::from(self.tokens.source);
        self.finish_with_source(source)
    }

    /// Like [`Parser::finish`] but reuses an existing shared source.
    pub fn finish_with_source(self, source: Arc<str>) -> (Tree, Vec<ParseError>) {
        debug_assert_eq!(&*source, self.tokens.source);
        let (green, errors) = self.finish_green();
        (Tree::new(source, green), errors)
    }

    /// Finishes an embedded tree without copying its source into a separate snapshot.
    pub fn finish_green(self) -> (GreenNode, Vec<ParseError>) {
        let (green, errors, _buffer) = self.finish_green_into_buffer();
        (green, errors)
    }

    fn finish_green_into_buffer(mut self) -> (GreenNode, Vec<ParseError>, Vec<Lexeme>) {
        #[cfg(debug_assertions)]
        assert_eq!(self.depth, 0, "parser: markers need to be completed");
        self.explicitly_consume_trivia();
        assert_eq!(
            self.emitted,
            self.tokens.len(),
            "parser: grammar did not consume all tokens"
        );
        // Release lexer storage before allocating the root's child array.
        let source_len = self.tokens.source.len();
        let buffer = self.tokens.into_buffer();
        self.builder.finish_node();
        let green = self.builder.finish();
        assert_eq!(
            usize::from(green.text_len()),
            source_len,
            "parser: tree did not cover the source"
        );
        (green, self.errors, buffer)
    }
}
