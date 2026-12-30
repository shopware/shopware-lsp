//! Lossless JavaScript/TypeScript lexer.
//!
//! Non-ASCII bytes are identifier characters, so every token boundary falls
//! on an ASCII byte (or the end of input) and never splits a UTF-8 character.

use swlsp_syntax::{Kind, Tokens};

use crate::syntax::*;

pub fn lex(source: &str) -> Tokens<'_> {
    let mut tokens = Tokens::default();
    lex_into(source, &mut tokens);
    tokens
}

pub fn lex_into<'a>(source: &'a str, tokens: &mut Tokens<'a>) {
    let bytes = source.as_bytes();
    tokens.reset(source, source.len() / 3 + 1);
    let mut position = 0;
    // Whether a `/` would start a regular expression instead of a division.
    let mut expects_operand = true;
    let mut template = Vec::new();
    let mut broken_templates = 0;
    while position < bytes.len() {
        if bytes[position] == b'`' && broken_templates < MAX_BROKEN_TEMPLATES {
            template.clear();
            match lex_template(bytes, position, 0, &mut template) {
                Some(end) => {
                    for &(kind, end) in &template {
                        tokens.push(kind, end);
                    }
                    expects_operand = false;
                    position = end;
                    continue;
                }
                None => broken_templates += 1,
            }
        }
        let (kind, end) = lex_token(bytes, position, &mut expects_operand);
        tokens.push(kind, end);
        position = end;
    }
}

/// How deep templates may nest inside `${…}` of each other.
const MAX_TEMPLATE_DEPTH: usize = 16;

/// After so many unclosed `${`, the rest of the file reads its templates as
/// plain strings. Each attempt may run to the end of the file.
const MAX_BROKEN_TEMPLATES: usize = 16;

/// The token at `position` with its end.
fn lex_token(source: &[u8], position: usize, expects_operand: &mut bool) -> (Kind, usize) {
    let (kind, length) = match expects_operand.then(|| scan_regex(source, position)) {
        Some(Some(length)) => (TK_REGEX, length),
        _ => next(source, position),
    };
    let end = position + length;
    if !matches!(
        kind,
        TK_WHITESPACE | TK_LINE_BREAK | TK_LINE_COMMENT | TK_BLOCK_COMMENT
    ) {
        *expects_operand = precedes_operand(kind, &source[position..end]);
    }
    (kind, end)
}

/// Appends the tokens of the template string at `position` and returns its
/// end. `None` when it, or a `${` in it, isn't closed: while such code is
/// typed, the string up to the next backtick is the better guess.
fn lex_template(
    source: &[u8],
    position: usize,
    depth: usize,
    tokens: &mut Vec<(Kind, usize)>,
) -> Option<usize> {
    if depth > MAX_TEMPLATE_DEPTH {
        return None;
    }
    let (mut end, mut interpolated) = scan_template_text(source, position + 1)?;
    tokens.push((
        if interpolated {
            TK_TEMPLATE_START
        } else {
            TK_TEMPLATE
        },
        end,
    ));
    while interpolated {
        let mut braces = 0usize;
        let mut expects_operand = true;
        loop {
            match *source.get(end)? {
                b'`' => {
                    end = lex_template(source, end, depth + 1, tokens)?;
                    expects_operand = false;
                    continue;
                }
                b'}' if braces == 0 => break,
                // No expression has one, so the `${` isn't closed yet.
                b';' if braces == 0 => return None,
                b'{' => braces += 1,
                b'}' => braces -= 1,
                _ => {}
            }
            let (kind, token_end) = lex_token(source, end, &mut expects_operand);
            tokens.push((kind, token_end));
            end = token_end;
        }
        (end, interpolated) = scan_template_text(source, end + 1)?;
        tokens.push((
            if interpolated {
                TK_TEMPLATE_MIDDLE
            } else {
                TK_TEMPLATE_END
            },
            end,
        ));
    }
    Some(end)
}

/// The end of the template text at `position`, behind its backtick or `${`,
/// and whether it was a `${`.
fn scan_template_text(source: &[u8], mut position: usize) -> Option<(usize, bool)> {
    loop {
        position += memchr::memchr3(b'`', b'\\', b'$', source.get(position..)?)?;
        match source[position] {
            b'`' => return Some((position + 1, false)),
            b'\\' => position += 2,
            _ if source.get(position + 1) == Some(&b'{') => return Some((position + 2, true)),
            _ => position += 1,
        }
    }
}

fn next(source: &[u8], position: usize) -> (Kind, usize) {
    let at = |offset: usize| source.get(position + offset).copied();
    match source[position] {
        b' ' | b'\t' | 0x0C => {
            let length = source[position..]
                .iter()
                .take_while(|byte| matches!(byte, b' ' | b'\t' | 0x0C))
                .count();
            (TK_WHITESPACE, length)
        }
        b'\r' if at(1) == Some(b'\n') => (TK_LINE_BREAK, 2),
        b'\r' | b'\n' => (TK_LINE_BREAK, 1),
        b'/' if at(1) == Some(b'/') => (TK_LINE_COMMENT, scan_line_comment(source, position)),
        b'/' if at(1) == Some(b'*') => (TK_BLOCK_COMMENT, scan_block_comment(source, position)),
        b'/' => (TK_OPERATOR, scan_operator(source, position)),
        quote @ (b'\'' | b'"') => (TK_STRING, scan_quoted(source, position, quote)),
        b'`' => (TK_TEMPLATE, scan_quoted(source, position, b'`')),
        b'(' => (TK_OPEN_PAREN, 1),
        b')' => (TK_CLOSE_PAREN, 1),
        b'{' => (TK_OPEN_BRACE, 1),
        b'}' => (TK_CLOSE_BRACE, 1),
        b'[' => (TK_OPEN_BRACKET, 1),
        b']' => (TK_CLOSE_BRACKET, 1),
        b'.' if at(1) == Some(b'.') && at(2) == Some(b'.') => (TK_OPERATOR, 3),
        b'.' => (TK_DOT, 1),
        b',' => (TK_COMMA, 1),
        b':' => (TK_COLON, 1),
        b';' => (TK_SEMICOLON, 1),
        b'?' if at(1) == Some(b'.') => (TK_OPTIONAL_CHAIN, 2),
        b'?' if at(1) == Some(b'?') && at(2) == Some(b'=') => (TK_OPERATOR, 3),
        b'?' if at(1) == Some(b'?') => (TK_OPERATOR, 2),
        b'?' => (TK_QUESTION, 1),
        b'=' if at(1) == Some(b'>') => (TK_ARROW, 2),
        b'=' => (TK_OPERATOR, scan_operator(source, position)),
        byte if is_identifier_start(byte) => {
            let end = scan_identifier(source, position);
            let kind = if is_keyword(&source[position..end]) {
                TK_KEYWORD
            } else {
                TK_IDENTIFIER
            };
            (kind, end - position)
        }
        byte if byte.is_ascii_digit() => (TK_NUMBER, scan_number(source, position) - position),
        byte if is_operator_byte(byte) => (TK_OPERATOR, scan_operator(source, position)),
        _ => (TK_UNKNOWN, 1),
    }
}

/// Whether an operand follows the token, so that a `/` after it starts a
/// regular expression. A closing brace or parenthesis counts as the end of a
/// value.
fn precedes_operand(kind: Kind, text: &[u8]) -> bool {
    match kind {
        TK_OPERATOR => !matches!(text, b"++" | b"--"),
        TK_KEYWORD => matches!(
            text,
            b"await"
                | b"case"
                | b"delete"
                | b"do"
                | b"else"
                | b"in"
                | b"instanceof"
                | b"new"
                | b"of"
                | b"return"
                | b"throw"
                | b"typeof"
                | b"void"
                | b"yield"
        ),
        TK_OPEN_PAREN | TK_OPEN_BRACE | TK_OPEN_BRACKET | TK_COMMA | TK_COLON | TK_SEMICOLON
        | TK_QUESTION | TK_ARROW | TK_TEMPLATE_START | TK_TEMPLATE_MIDDLE => true,
        _ => false,
    }
}

/// The length of the regular expression literal at `position`, with its flags.
/// `None` when it isn't closed on its line.
fn scan_regex(source: &[u8], position: usize) -> Option<usize> {
    if source[position] != b'/' || matches!(source.get(position + 1), Some(b'/' | b'*')) {
        return None;
    }
    let mut end = position + 1;
    let mut in_class = false;
    loop {
        match *source.get(end)? {
            b'\r' | b'\n' => return None,
            b'\\' if !matches!(source.get(end + 1), Some(b'\r' | b'\n')) => end += 1,
            b'[' => in_class = true,
            b']' => in_class = false,
            b'/' if !in_class => return Some(scan_identifier(source, end) - position),
            _ => {}
        }
        end += 1;
    }
}

#[inline]
fn index_any2(source: &[u8], start: usize, first: u8, second: u8) -> usize {
    let Some(rest) = source.get(start..) else {
        return source.len();
    };
    memchr::memchr2(first, second, rest).map_or(source.len(), |offset| start + offset)
}

fn scan_line_comment(source: &[u8], position: usize) -> usize {
    index_any2(source, position + 2, b'\r', b'\n') - position
}

fn scan_block_comment(source: &[u8], position: usize) -> usize {
    let mut end = position + 2;
    while end + 1 < source.len() {
        let Some(offset) = memchr::memchr(b'*', &source[end..]) else {
            return source.len() - position;
        };
        end += offset;
        if end + 1 < source.len() && source[end + 1] == b'/' {
            return end - position + 2;
        }
        end += 1;
    }
    source.len() - position
}

fn scan_quoted(source: &[u8], position: usize, quote: u8) -> usize {
    let mut end = position + 1;
    while end < source.len() {
        end = index_any2(source, end, quote, b'\\');
        if end >= source.len() {
            break;
        }
        if source[end] == quote {
            return end - position + 1;
        }
        end += 2;
    }
    source.len() - position
}

fn scan_identifier(source: &[u8], position: usize) -> usize {
    let mut end = position + 1;
    while end < source.len() && is_identifier_continue(source[end]) {
        end += 1;
    }
    end
}

fn scan_number(source: &[u8], position: usize) -> usize {
    let mut end = position + 1;
    while end < source.len() && (is_identifier_continue(source[end]) || source[end] == b'.') {
        end += 1;
    }
    end
}

fn scan_operator(source: &[u8], position: usize) -> usize {
    let mut end = position + 1;
    while end < source.len() && end - position < 4 && is_operator_byte(source[end]) {
        if source[end] == b'/' {
            break;
        }
        end += 1;
    }
    end - position
}

fn is_identifier_start(value: u8) -> bool {
    value == b'_' || value == b'$' || value.is_ascii_alphabetic() || value >= 0x80
}

fn is_identifier_continue(value: u8) -> bool {
    is_identifier_start(value) || value.is_ascii_digit()
}

fn is_operator_byte(value: u8) -> bool {
    matches!(
        value,
        b'+' | b'-' | b'*' | b'%' | b'=' | b'!' | b'<' | b'>' | b'&' | b'|' | b'^' | b'~' | b'/'
    )
}

fn is_keyword(text: &[u8]) -> bool {
    matches!(
        text,
        b"as"
            | b"async"
            | b"await"
            | b"break"
            | b"case"
            | b"catch"
            | b"class"
            | b"const"
            | b"continue"
            | b"debugger"
            | b"default"
            | b"delete"
            | b"do"
            | b"else"
            | b"export"
            | b"extends"
            | b"false"
            | b"finally"
            | b"for"
            | b"from"
            | b"function"
            | b"get"
            | b"if"
            | b"import"
            | b"in"
            | b"instanceof"
            | b"let"
            | b"new"
            | b"null"
            | b"of"
            | b"return"
            | b"satisfies"
            | b"set"
            | b"static"
            | b"super"
            | b"switch"
            | b"this"
            | b"throw"
            | b"true"
            | b"try"
            | b"typeof"
            | b"undefined"
            | b"var"
            | b"void"
            | b"while"
            | b"with"
            | b"yield"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lossless_javascript() {
        let source = "import template from './x.html.twig';\nexport default { props: { title: String }, load: () => import('./x') }; // end";
        let tokens = lex(source);
        let rebuilt: String = tokens.iter().map(|token| token.text).collect();
        assert_eq!(rebuilt, source);
        let kinds: Vec<Kind> = tokens.iter().map(|token| token.kind).collect();
        assert!(kinds.contains(&TK_STRING));
        assert!(kinds.contains(&TK_ARROW));
        assert!(kinds.contains(&TK_LINE_COMMENT));
    }

    #[test]
    fn incomplete_string() {
        let tokens = lex("Component.extend('child', 'sw-parent");
        let last = tokens.last().unwrap();
        assert_eq!(last.kind, TK_STRING);
        assert_eq!(last.text, "'sw-parent");
    }

    #[test]
    fn regular_expressions() {
        let regexes = |source: &str| {
            let tokens = lex(source);
            let rebuilt: String = tokens.iter().map(|token| token.text).collect();
            assert_eq!(rebuilt, source);
            tokens
                .iter()
                .filter(|token| token.kind == TK_REGEX)
                .map(|token| token.text.to_owned())
                .collect::<Vec<_>>()
        };
        for (source, expected) in [
            ("/}}/.test(value)", "/}}/"),
            ("value.match(/^(\"|'|`)[/{]\\//gi)", "/^(\"|'|`)[/{]\\//gi"),
            ("return /* why */ /`ü/u;", "/`ü/u"),
            ("a = b ? /{/ : c", "/{/"),
        ] {
            assert_eq!(regexes(source), [expected], "{source}");
        }
        for source in [
            "a / b / c",
            "(a) / 2 / b",
            "list[0] / 2 / b",
            "i++ / 2 / b",
            "this / 2 / b",
            "return /open\n/ 2",
            "// a / b /",
            "= /",
            "= /\\",
        ] {
            assert!(regexes(source).is_empty(), "{source}");
        }
    }

    #[test]
    fn non_ascii_stays_on_character_boundaries() {
        for source in ["const ä = 'ö\\", "/* ü", "x\\ü", "1ü.2", "'\\ü'"] {
            let rebuilt: String = lex(source).iter().map(|token| token.text).collect();
            assert_eq!(rebuilt, source);
        }
    }
}
