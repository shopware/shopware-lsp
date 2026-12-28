//! SCSS lexer.

use swlsp_syntax::{Kind, Tokens};

use crate::syntax::*;

pub fn lex(source: &str) -> Tokens<'_> {
    let mut tokens = Tokens::default();
    lex_into(source, &mut tokens);
    tokens
}

pub fn lex_into<'a>(source: &'a str, tokens: &mut Tokens<'a>) {
    tokens.reset(source, source.len() / 3 + 1);
    Lexer {
        source: source.as_bytes(),
        tokens,
        position: 0,
        interpolations: Vec::new(),
        lookahead: Lookahead {
            budget: 4096 + 16 * source.len(),
        },
    }
    .run();
}

/// How far the closing brace of an interpolation in a string is looked for.
const MAX_INTERPOLATION: usize = 1000;
/// How deep strings nest in the interpolations of strings.
const MAX_NESTING: usize = 4;

/// Splits a string at its interpolations: `"a #{$b} c"` is `"a `, `#{`, `$b`,
/// `}` and ` c"`. A string without one is a single token, and so is one that
/// never ends.
struct Lexer<'a, 'b> {
    source: &'a [u8],
    tokens: &'b mut Tokens<'a>,
    position: usize,
    /// The interpolations of strings around the position, innermost last.
    interpolations: Vec<Interpolation>,
    lookahead: Lookahead,
}

/// An open interpolation in a string.
struct Interpolation {
    quote: u8,
    /// Where the string ends.
    string_end: usize,
    /// Where its content ends at the latest: in front of the closing quote
    /// when the brace is missing, as it is while typing.
    limit: usize,
    is_closed: bool,
    open_braces: usize,
}

impl Lexer<'_, '_> {
    fn run(mut self) {
        loop {
            let limit = self.limit();
            if self.position >= limit {
                match self.interpolations.pop() {
                    Some(interpolation) if !interpolation.is_closed => {
                        for _ in 0..=interpolation.open_braces {
                            self.tokens.push_missing(TK_CLOSE_BRACE);
                        }
                        self.string(self.position, interpolation.quote, interpolation.string_end);
                        continue;
                    }
                    Some(_) => continue,
                    None => return,
                }
            }
            let quote = self.source[self.position];
            if matches!(quote, b'"' | b'\'') {
                let content = self.position + 1;
                let source = &self.source[..limit];
                let end = if first_interpolation(source, content, quote).is_some()
                    && self.interpolations.len() < MAX_NESTING
                {
                    self.lookahead
                        .string_end(source, content, quote, self.interpolations.len())
                } else {
                    None
                };
                match end {
                    Some(end) => self.string(content, quote, end),
                    None => {
                        let length = scan_quoted(source, self.position, quote);
                        self.push(string_kind(quote), self.position + length);
                    }
                }
                continue;
            }
            let (kind, length) = next(&self.source[..limit], self.position);
            self.push(kind, self.position + length);
            let Some(interpolation) = self.interpolations.last_mut() else {
                continue;
            };
            match kind {
                TK_OPEN_BRACE | TK_INTERPOLATION_OPEN => interpolation.open_braces += 1,
                TK_CLOSE_BRACE if interpolation.open_braces > 0 => interpolation.open_braces -= 1,
                TK_CLOSE_BRACE => {
                    let (quote, end) = (interpolation.quote, interpolation.string_end);
                    self.interpolations.pop();
                    if self.position < end {
                        self.string(self.position, quote, end);
                    }
                }
                _ => {}
            }
        }
    }

    /// Where the source ends for the current position.
    fn limit(&self) -> usize {
        self.interpolations
            .last()
            .map_or(self.source.len(), |interpolation| interpolation.limit)
    }

    fn push(&mut self, kind: Kind, end: usize) {
        self.tokens.push(kind, end);
        self.position = end;
    }

    /// The text of a string up to its next interpolation or its `end`.
    /// `content` is behind the opening quote, if that comes first.
    fn string(&mut self, content: usize, quote: u8, end: usize) {
        let limit = self.limit();
        let Some(open) = first_interpolation(&self.source[..end], content, quote) else {
            self.push(string_kind(quote), end);
            return;
        };
        if open > self.position {
            self.push(string_kind(quote), open);
        }
        let start = open + 2;
        self.push(TK_INTERPOLATION_OPEN, start);
        let is_closed = self
            .lookahead
            .interpolation_end(&self.source[..limit], start, self.interpolations.len())
            .is_some();
        self.interpolations.push(Interpolation {
            quote,
            string_end: end,
            limit: if is_closed { limit } else { end - 1 },
            is_closed,
            open_braces: 0,
        });
    }
}

fn string_kind(quote: u8) -> Kind {
    if quote == b'"' {
        TK_DOUBLE_QUOTED_STRING
    } else {
        TK_SINGLE_QUOTED_STRING
    }
}

/// The next `#{` in the text of a string, `None` when the string ends first.
fn first_interpolation(source: &[u8], mut position: usize, quote: u8) -> Option<usize> {
    while position < source.len() {
        match source[position] {
            byte if byte == quote => return None,
            b'\\' => position += 2,
            b'#' if source.get(position + 1) == Some(&b'{') => return Some(position),
            _ => position += 1,
        }
    }
    None
}

/// Finds where strings with interpolations end. Its budget keeps the time
/// for input such as `"#{"#{"#{` linear; once spent, nothing is found.
struct Lookahead {
    budget: usize,
}

impl Lookahead {
    fn spend(&mut self) -> Option<()> {
        self.budget = self.budget.checked_sub(1)?;
        Some(())
    }

    /// The end of a string whose text goes on at `position`, `None` when the
    /// closing quote is missing. A quote in an interpolation does not close it.
    fn string_end(
        &mut self,
        source: &[u8],
        mut position: usize,
        quote: u8,
        nesting: usize,
    ) -> Option<usize> {
        while position < source.len() {
            self.spend()?;
            match source[position] {
                byte if byte == quote => return Some(position + 1),
                b'\\' => position += 2,
                b'#' if source.get(position + 1) == Some(&b'{') => {
                    position += 2;
                    position = self
                        .interpolation_end(source, position, nesting)
                        .unwrap_or(position);
                }
                _ => position += 1,
            }
        }
        None
    }

    /// The end of an interpolation of a string whose content starts at
    /// `start`. One that does not end on its line is still being typed.
    fn interpolation_end(&mut self, source: &[u8], start: usize, nesting: usize) -> Option<usize> {
        let source = &source[..source.len().min(start + MAX_INTERPOLATION)];
        let mut position = start;
        let mut open_braces = 0usize;
        while position < source.len() {
            self.spend()?;
            let quote = source[position];
            if matches!(quote, b'"' | b'\'') {
                if nesting + 1 >= MAX_NESTING {
                    return None;
                }
                position = self.string_end(source, position + 1, quote, nesting + 1)?;
                continue;
            }
            let (kind, length) = next(source, position);
            position += length;
            match kind {
                TK_OPEN_BRACE | TK_INTERPOLATION_OPEN => open_braces += 1,
                TK_CLOSE_BRACE if open_braces == 0 => return Some(position),
                TK_CLOSE_BRACE => open_braces -= 1,
                TK_LINE_BREAK | TK_SEMICOLON | TK_LINE_COMMENT => return None,
                _ => {}
            }
        }
        None
    }
}

fn next(source: &[u8], position: usize) -> (Kind, usize) {
    let at = |index: usize| source.get(index).copied();
    match source[position] {
        b' ' | b'\t' | 0x0C => {
            let length = source[position..]
                .iter()
                .take_while(|byte| matches!(byte, b' ' | b'\t' | 0x0C))
                .count();
            (TK_WHITESPACE, length)
        }
        b'\r' if at(position + 1) == Some(b'\n') => (TK_LINE_BREAK, 2),
        b'\r' | b'\n' => (TK_LINE_BREAK, 1),
        b'/' if at(position + 1) == Some(b'*') => {
            (TK_BLOCK_COMMENT, scan_block_comment(source, position))
        }
        b'/' if at(position + 1) == Some(b'/') && is_line_comment_start(source, position) => {
            (TK_LINE_COMMENT, scan_line_comment(source, position))
        }
        b'/' => (TK_OPERATOR, 1),
        b'{' => (TK_OPEN_BRACE, 1),
        b'}' => (TK_CLOSE_BRACE, 1),
        b'(' => (TK_OPEN_PAREN, 1),
        b')' => (TK_CLOSE_PAREN, 1),
        b'[' => (TK_OPEN_BRACKET, 1),
        b']' => (TK_CLOSE_BRACKET, 1),
        b':' => (TK_COLON, 1),
        b';' => (TK_SEMICOLON, 1),
        b',' => (TK_COMMA, 1),
        b'\'' => (
            TK_SINGLE_QUOTED_STRING,
            scan_quoted(source, position, b'\''),
        ),
        b'"' => (TK_DOUBLE_QUOTED_STRING, scan_quoted(source, position, b'"')),
        b'#' if at(position + 1) == Some(b'{') => (TK_INTERPOLATION_OPEN, 2),
        b'#' => (TK_HASH, 1),
        b'$' if at(position + 1).is_some_and(is_name_start) => {
            (TK_VARIABLE, scan_name(source, position + 1) - position)
        }
        b'@' if at(position + 1).is_some_and(is_name_start) => {
            (TK_AT_KEYWORD, scan_name(source, position + 1) - position)
        }
        b'$' | b'@' => (TK_OPERATOR, 1),
        first @ (b'+' | b'-' | b'*' | b'%' | b'=' | b'!' | b'<' | b'>' | b'&' | b'|' | b'~'
        | b'^') => {
            if first == b'-'
                && (at(position + 1).is_some_and(is_name_start)
                    || (at(position + 1) == Some(b'-')
                        && at(position + 2).is_some_and(is_name_start)))
            {
                return (TK_IDENTIFIER, scan_name(source, position) - position);
            }
            match at(position + 1) {
                Some(second) if is_operator_pair(first, second) => (TK_OPERATOR, 2),
                _ => (TK_OPERATOR, 1),
            }
        }
        byte if byte.is_ascii_digit()
            || (byte == b'.' && at(position + 1).is_some_and(|b| b.is_ascii_digit())) =>
        {
            (TK_NUMBER, scan_number(source, position) - position)
        }
        byte if is_name_start(byte) || byte == b'\\' => {
            // A trailing lone backslash scans as an empty name; consume the
            // byte so the lexer always advances.
            (
                TK_IDENTIFIER,
                (scan_name(source, position) - position).max(1),
            )
        }
        // Non-ASCII bytes are name starts, so unknown input is always ASCII.
        _ => (TK_UNKNOWN, 1),
    }
}

fn scan_block_comment(source: &[u8], position: usize) -> usize {
    source[position + 2..]
        .windows(2)
        .position(|pair| pair == b"*/")
        .map_or(source.len() - position, |index| index + 4)
}

fn scan_line_comment(source: &[u8], position: usize) -> usize {
    source[position + 2..]
        .iter()
        .position(|byte| matches!(byte, b'\r' | b'\n'))
        .map_or(source.len() - position, |index| index + 2)
}

fn scan_quoted(source: &[u8], position: usize, quote: u8) -> usize {
    let mut end = position + 1;
    while end < source.len() {
        match source[end] {
            byte if byte == quote => return end - position + 1,
            b'\\' => end += 2,
            _ => end += 1,
        }
    }
    // An escape may have jumped into the middle of a multi-byte character.
    source.len() - position
}

fn scan_name(source: &[u8], position: usize) -> usize {
    let mut end = position;
    while end < source.len() {
        if is_name_continue(source[end]) {
            end += 1;
        } else if source[end] == b'\\' && end + 1 < source.len() {
            // An escaped multi-byte character is completed by its
            // continuation bytes, which are name characters.
            end += 2;
        } else {
            break;
        }
    }
    end
}

fn scan_number(source: &[u8], position: usize) -> usize {
    let digit = |index: usize| source.get(index).is_some_and(u8::is_ascii_digit);
    let mut end = position;
    if source[end] == b'.' {
        end += 1;
    }
    while digit(end) {
        end += 1;
    }
    if source.get(end) == Some(&b'.') {
        end += 1;
        while digit(end) {
            end += 1;
        }
    }
    if matches!(source.get(end), Some(b'e' | b'E')) {
        let mut exponent = end + 1;
        if matches!(source.get(exponent), Some(b'+' | b'-')) {
            exponent += 1;
        }
        if digit(exponent) {
            end = exponent + 1;
            while digit(end) {
                end += 1;
            }
        }
    }
    while source
        .get(end)
        .is_some_and(|byte| is_name_continue(*byte) || *byte == b'%')
    {
        end += 1;
    }
    end
}

fn is_name_start(value: u8) -> bool {
    value.is_ascii_alphabetic() || value == b'_' || value >= 0x80
}

fn is_name_continue(value: u8) -> bool {
    is_name_start(value) || value.is_ascii_digit() || value == b'-'
}

fn is_operator_pair(first: u8, second: u8) -> bool {
    match first {
        b'=' | b'!' | b'<' | b'>' => second == b'=',
        b'&' => second == b'&',
        b'|' => second == b'|',
        _ => false,
    }
}

fn is_line_comment_start(source: &[u8], position: usize) -> bool {
    position == 0
        || matches!(
            source[position - 1],
            b' ' | b'\t' | b'\r' | b'\n' | 0x0C | b';' | b'{' | b'}'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lossless_and_recognizes_scss() {
        let source = "$color: #fff;\n.button-#{$variant} {\n  color: feature(\"ACCESSIBILITY_TWEAKS\");\n  // comment\n}";
        let tokens = lex(source);
        let reconstructed: String = tokens.iter().map(|token| token.text).collect();
        assert_eq!(reconstructed, source);
        for kind in [
            TK_VARIABLE,
            TK_INTERPOLATION_OPEN,
            TK_DOUBLE_QUOTED_STRING,
            TK_LINE_COMMENT,
        ] {
            assert!(
                tokens.iter().any(|token| token.kind == kind),
                "missing {kind:?}: {tokens:?}"
            );
        }
    }

    #[test]
    fn url_is_not_a_line_comment() {
        let tokens = lex("background: url(data:image/png;base64,abc//def==);");
        assert!(
            tokens.iter().all(|token| token.kind != TK_LINE_COMMENT),
            "{tokens:?}"
        );
    }

    #[test]
    fn edge_tokens() {
        let kinds = |source| {
            lex(source)
                .iter()
                .map(|token| (token.kind, token.text))
                .collect::<Vec<_>>()
        };
        assert_eq!(kinds("--gap"), [(TK_IDENTIFIER, "--gap")]);
        assert_eq!(
            kinds("-1.5e3px"),
            [(TK_OPERATOR, "-"), (TK_NUMBER, "1.5e3px")]
        );
        assert_eq!(kinds(".5%"), [(TK_NUMBER, ".5%")]);
        assert_eq!(kinds("a\\"), [(TK_IDENTIFIER, "a"), (TK_IDENTIFIER, "\\")]);
        assert_eq!(kinds("/* x"), [(TK_BLOCK_COMMENT, "/* x")]);
        assert_eq!(kinds("/**/"), [(TK_BLOCK_COMMENT, "/**/")]);
        assert_eq!(kinds("'a\\'"), [(TK_SINGLE_QUOTED_STRING, "'a\\'")]);
        assert_eq!(kinds("\r\n"), [(TK_LINE_BREAK, "\r\n")]);
        assert_eq!(kinds("é"), [(TK_IDENTIFIER, "é")]);
        assert_eq!(
            kinds("<= && @ $"),
            [
                (TK_OPERATOR, "<="),
                (TK_WHITESPACE, " "),
                (TK_OPERATOR, "&&"),
                (TK_WHITESPACE, " "),
                (TK_OPERATOR, "@"),
                (TK_WHITESPACE, " "),
                (TK_OPERATOR, "$"),
            ]
        );
    }

    /// The tokens of `source` between bars.
    fn split(source: &str) -> String {
        let tokens = lex(source);
        let texts: Vec<&str> = tokens.iter().map(|token| token.text).collect();
        assert_eq!(texts.concat(), source);
        texts.join("|")
    }

    #[test]
    fn strings_are_split_at_interpolations() {
        for (source, expected) in [
            (r##""a""##, r##""a""##),
            (r##""a #{$b} c" d"##, r##""a |#{|$b|}| c"| |d"##),
            (r##"'#{$a}#{$b}'"##, r##"'|#{|$a|}|#{|$b|}|'"##),
            (r##""\#{$a}";"##, r##""\#{$a}"|;"##),
            // Quotes in an interpolation do not close the string.
            (
                r##""#{f("}", 'x#{$a}')}";"##,
                r##""|#{|f|(|"}"|,| |'x|#{|$a|}|'|)|}|"|;"##,
            ),
            // Without a closing brace the string still ends at its quote.
            (r##""a #{$b";"##, r##""a |#{|$b||"|;"##),
            (r##""a #{f($b";"##, r##""a |#{|f|(|$b||"|;"##),
            (r##""#{" d"##, r##""|#{||"| |d"##),
            (
                "\"#{$a\";\n.b { c: \"d\"; }",
                "\"|#{|$a||\"|;|\n|.|b| |{| |c|:| |\"d\"|;| |}",
            ),
            (r##""a #{$b}"##, r##""a #{$b}"##),
        ] {
            assert_eq!(split(source), expected);
        }
    }

    #[test]
    fn any_nesting_of_strings_and_interpolations_is_lossless() {
        let parts = ["\"", "'", "#{", "}", "{", "$a", "\\", "é", "\n", ";"];
        let mut state = 7u64;
        for _ in 0..20_000 {
            let mut source = String::new();
            for _ in 0..14 {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                source.push_str(parts[(state >> 33) as usize % parts.len()]);
            }
            split(&source);
        }
        split(&"\"#{".repeat(5_000));
        split(&"\"#{'#{".repeat(2_000));
    }
}
