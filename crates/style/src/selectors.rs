//! What `@extend` can name: its targets, the placeholder selectors, and the
//! classes a stylesheet generates (`.btn-#{$color}`).

use std::collections::HashSet;

use swlsp_parser_scss::query as scssquery;
use swlsp_parser_scss::syntax::{
    SCSS_AT_RULE, SCSS_BLOCK, SCSS_INTERPOLATION, SCSS_PARENTHESIZED, SCSS_RULE, SCSS_STRING,
    TK_AT_KEYWORD, TK_CLOSE_BRACE, TK_COLON, TK_COMMA, TK_IDENTIFIER, TK_INTERPOLATION_OPEN,
};
use swlsp_syntax::rowan::NodeOrToken;
use swlsp_syntax::{SyntaxElement, SyntaxNode, SyntaxNodeExt, SyntaxToken};
use swlsp_uriutil::filepath;

use crate::classes::{class_declarations, decode_css_identifier};
use crate::model::{ByteRange, ClassOccurrence, ClassOccurrenceKind};

/// Stands for any text in the name of a generated class.
const ANY: char = '*';
/// Stands for nothing or text starting with a dash: Bootstrap's `$infix`.
const INFIX: char = '~';

/// While a selector is read, the interpolations and `&` are characters no
/// selector contains.
const ANY_MARK: char = '\u{e000}';
const INFIX_MARK: char = '\u{e001}';
const PARENT_MARK: char = '\u{e002}';

/// The class or placeholder an `@extend` names. The name of a placeholder
/// starts with `%`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtendTarget {
    pub occurrence: ClassOccurrence,
    /// Whether the rule ends in `!optional`, so the target may be missing.
    pub optional: bool,
}

/// The static targets of every `@extend` below `root`, in source order.
pub fn extend_targets(path: &str, root: &SyntaxNode) -> Vec<ExtendTarget> {
    if !matches!(
        filepath::ext(path).to_lowercase().as_str(),
        ".scss" | ".vue"
    ) {
        return Vec::new();
    }
    let mut result = Vec::new();
    for rule in scssquery::nodes(root, &[SCSS_AT_RULE]) {
        if !is_at_rule(&rule, "@extend") {
            continue;
        }
        let selector = Selector::read(prelude(&rule));
        let optional = selector.chars.iter().any(|(char, _)| *char == '!');
        let mut names = Vec::new();
        selector.names(&[], &mut names);
        result.extend(
            names
                .into_iter()
                .filter(|(name, _)| !is_generated(name))
                .map(|(name, range)| ExtendTarget {
                    occurrence: occurrence(path, name, range, ClassOccurrenceKind::Usage),
                    optional,
                }),
        );
    }
    result
}

/// The placeholder selectors (`%name`) below `root`, in source order. A name
/// and its range start with the `%`.
pub(crate) fn placeholder_declarations(path: &str, root: &SyntaxNode) -> Vec<ClassOccurrence> {
    let mut names = Vec::new();
    walk(root, &unknown_parent(), &mut names);
    names
        .into_iter()
        .filter(|(name, _)| name.starts_with('%') && !is_generated(name))
        .map(|(name, range)| occurrence(path, name, range, ClassOccurrenceKind::Declaration))
        .collect()
}

/// The classes and placeholders of a stylesheet whose names contain an
/// interpolation, as patterns [`matches_generated`] reads, and the ones that
/// follow from a mixin's caller or a string (`"#{$self}__title"`).
pub fn generated_classes(path: &str, root: &SyntaxNode) -> Vec<ClassOccurrence> {
    let mut names = Vec::new();
    walk(root, &unknown_parent(), &mut names);
    // Its selectors are built from the maps read below.
    if filepath::to_slash(path).ends_with("bootstrap/scss/mixins/_utilities.scss") {
        names.retain(|(name, _)| name.contains(|char| !matches!(char, ANY | INFIX)));
    }
    for string in scssquery::nodes(root, &[SCSS_STRING]) {
        if let Some(token) = scssquery::string_token(&string) {
            selectors_in_string(&token, &mut names);
        }
    }
    for map in scssquery::nodes(root, &[SCSS_PARENTHESIZED]) {
        utility_classes(&map, &mut names);
    }
    let declared: HashSet<String> = class_declarations(path, root)
        .into_iter()
        .map(|declaration| declaration.name)
        .collect();
    let mut seen = HashSet::new();
    names.retain(|name| !declared.contains(&name.0) && seen.insert(name.clone()));
    names
        .into_iter()
        .map(|(name, range)| occurrence(path, name, range, ClassOccurrenceKind::Declaration))
        .collect()
}

/// Whether the pattern of a generated class can produce `name`.
pub fn matches_generated(pattern: &str, name: &str) -> bool {
    // Whether the pattern read so far can end at each position of `name`.
    let mut ends = vec![false; name.len() + 1];
    ends[0] = true;
    let bytes = name.as_bytes();
    for char in pattern.bytes() {
        let mut next = vec![false; ends.len()];
        let mut open = false;
        for position in 0..ends.len() {
            match char as char {
                ANY => {
                    open |= ends[position];
                    next[position] = open;
                }
                INFIX => {
                    next[position] = ends[position] || open;
                    open |= ends[position] && bytes.get(position) == Some(&b'-');
                }
                _ => {
                    next[position] =
                        position > 0 && ends[position - 1] && bytes[position - 1] == char;
                }
            }
        }
        ends = next;
    }
    ends[name.len()]
}

/// How much of the name a pattern spells out.
pub fn literal_length(pattern: &str) -> usize {
    pattern
        .chars()
        .filter(|char| !matches!(*char, ANY | INFIX))
        .count()
}

fn is_generated(name: &str) -> bool {
    name.contains([ANY, INFIX])
}

fn occurrence(
    path: &str,
    name: String,
    range: ByteRange,
    kind: ClassOccurrenceKind,
) -> ClassOccurrence {
    ClassOccurrence {
        name,
        file: path.to_owned(),
        range,
        kind,
        ..ClassOccurrence::default()
    }
}

/// `&` in a mixin, or where the parent selector is not known.
fn unknown_parent() -> Vec<String> {
    vec![format!(".{ANY}")]
}

fn is_at_rule(node: &SyntaxNode, name: &str) -> bool {
    node.kind() == SCSS_AT_RULE
        && node
            .child_token_of_kind(TK_AT_KEYWORD)
            .is_some_and(|keyword| keyword.text().eq_ignore_ascii_case(name))
}

/// What stands between the keyword of an at-rule, if any, and its block.
fn prelude(rule: &SyntaxNode) -> impl Iterator<Item = SyntaxElement> {
    rule.children_with_tokens()
        .take_while(|element| element.kind() != SCSS_BLOCK)
        .filter(|element| element.kind() != TK_AT_KEYWORD)
}

/// Collects the names of every selector below `node`. `parents` are the last
/// simple selectors `&` can stand for.
fn walk(node: &SyntaxNode, parents: &[String], names: &mut Vec<(String, ByteRange)>) {
    for child in node.children() {
        if child.kind() == SCSS_RULE || is_at_rule(&child, "@at-root") {
            let tails = Selector::read(prelude(&child)).names(parents, names);
            let nested = if tails.is_empty() { parents } else { &tails };
            for block in child.children().filter(|node| node.kind() == SCSS_BLOCK) {
                walk(&block, nested, names);
            }
        } else if is_at_rule(&child, "@mixin") {
            walk(&child, &unknown_parent(), names);
        } else {
            walk(&child, parents, names);
        }
    }
}

/// A selector as characters with their source ranges.
struct Selector {
    chars: Vec<(char, ByteRange)>,
}

impl Selector {
    fn read(elements: impl Iterator<Item = SyntaxElement>) -> Self {
        let mut selector = Self { chars: Vec::new() };
        for element in elements {
            selector.push(element);
        }
        selector
    }

    fn push(&mut self, element: SyntaxElement) {
        let node = match element {
            NodeOrToken::Token(token) => return self.push_token(&token),
            NodeOrToken::Node(node) => node,
        };
        if node.kind() != SCSS_INTERPOLATION {
            for child in node.children_with_tokens() {
                self.push(child);
            }
            return;
        }
        // Whitespace before the interpolation is part of its node.
        let mut content = String::new();
        let mut range = ByteRange::from(node.text_range());
        for token in node
            .descendants_with_tokens()
            .filter_map(NodeOrToken::into_token)
        {
            match token.kind() {
                TK_INTERPOLATION_OPEN if content.is_empty() => {
                    range.start = token.text_range().start().into();
                }
                TK_CLOSE_BRACE => {}
                kind if kind.is_trivia() => {
                    if u32::from(token.text_range().start()) == range.start {
                        self.push_token(&token);
                        range.start = token.text_range().end().into();
                    }
                }
                _ => content.push_str(token.text()),
            }
        }
        let mark = match content.as_str() {
            "&" => PARENT_MARK,
            "$infix" => INFIX_MARK,
            _ => ANY_MARK,
        };
        self.chars.push((mark, range));
    }

    fn push_token(&mut self, token: &SyntaxToken) {
        let start = u32::from(token.text_range().start());
        if token.kind().is_trivia() {
            self.chars.push((' ', token.text_range().into()));
            return;
        }
        self.chars
            .extend(token.text().char_indices().map(|(offset, char)| {
                let start = start + offset as u32;
                (char, ByteRange::new(start, start + char.len_utf8() as u32))
            }));
    }

    /// Collects the classes and placeholders of the selector. Returns its last
    /// simple selectors, which a nested `&-suffix` continues.
    fn names(&self, parents: &[String], names: &mut Vec<(String, ByteRange)>) -> Vec<String> {
        let mut tails: Vec<String> = Vec::new();
        let mut current: Vec<String> = Vec::new();
        let mut depth = 0usize;
        let mut position = 0;
        while let Some((char, range)) = self.chars.get(position).cloned() {
            position += 1;
            let mut found = Vec::new();
            match char {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                '[' => {
                    while self.chars.get(position).is_some_and(|next| next.0 != ']') {
                        position += 1;
                    }
                    found.push(String::new());
                }
                ',' if depth == 0 => tails.append(&mut current),
                '.' | '%' => {
                    let (name, name_range) = self.name(&mut position);
                    if let Some(mut name_range) = name_range {
                        if char == '%' {
                            name_range.start = range.start;
                        }
                        let class = format!("{char}{name}");
                        push_name(&class, name_range, names);
                        found.push(class);
                    }
                }
                '&' | PARENT_MARK => {
                    let (suffix, suffix_range) = self.name(&mut position);
                    for parent in parents {
                        let full = format!("{parent}{suffix}");
                        if let Some(suffix_range) = suffix_range {
                            push_name(&full, ByteRange::new(range.start, suffix_range.end), names);
                        }
                        found.push(full);
                    }
                }
                ':' | '#' => {
                    self.name(&mut position);
                    found.push(String::new());
                }
                _ if is_name_char(char) => {
                    position -= 1;
                    let (name, name_range) = self.name(&mut position);
                    // `#{$self}__title`; `#{$self}` alone repeats a selector.
                    if name.starts_with(ANY)
                        && let Some(name_range) = name_range
                        && literal_length(&name) > 0
                    {
                        push_name(&format!(".{name}"), name_range, names);
                    }
                    found.push(if name.starts_with(ANY) {
                        format!(".{name}")
                    } else {
                        String::new()
                    });
                }
                _ => {}
            }
            if depth == 0 && !found.is_empty() {
                current = found;
            }
        }
        tails.append(&mut current);
        let mut seen = HashSet::new();
        tails.retain(|tail| seen.insert(tail.clone()));
        tails
    }

    /// Reads the name starting at `position`.
    fn name(&self, position: &mut usize) -> (String, Option<ByteRange>) {
        let mut raw = String::new();
        let mut range: Option<ByteRange> = None;
        while let Some((char, char_range)) = self.chars.get(*position) {
            let escaped = raw.ends_with('\\') && !raw.ends_with("\\\\");
            if !escaped && !is_name_char(*char) {
                break;
            }
            raw.push(match *char {
                ANY_MARK => ANY,
                INFIX_MARK => INFIX,
                char => char,
            });
            range = Some(ByteRange::new(
                range.map_or(char_range.start, |range| range.start),
                char_range.end,
            ));
            *position += 1;
        }
        (decode_css_identifier(&raw), range)
    }
}

/// Records `.class` without its dot and `%placeholder` as it is.
fn push_name(selector: &str, range: ByteRange, names: &mut Vec<(String, ByteRange)>) {
    if let Some(class) = selector.strip_prefix('.') {
        names.push((class.to_owned(), range));
    } else if selector.starts_with('%') {
        names.push((selector.to_owned(), range));
    }
}

fn is_name_char(char: char) -> bool {
    char.is_alphanumeric()
        || matches!(char, '-' | '_' | '\\' | ANY_MARK | INFIX_MARK)
        || (!char.is_ascii() && char != PARENT_MARK)
}

/// `$self: ".card"` and `@include theme(".card, %panel")`.
fn selectors_in_string(token: &SyntaxToken, names: &mut Vec<(String, ByteRange)>) {
    let text = token.text();
    let inner = text.trim_matches(['"', '\'']);
    for word in inner.split([' ', ',']) {
        let Some(name) = word.strip_prefix(['.', '%']) else {
            continue;
        };
        if name.starts_with(|char: char| char.is_ascii_digit())
            || name.is_empty()
            || !name.chars().all(is_name_char)
        {
            continue;
        }
        push_name(word, token.text_range().into(), names);
    }
}

/// The classes Bootstrap's utility API generates from an entry of its map:
/// `(property: display, class: d, values: …)` stands for `.d-…`.
fn utility_classes(map: &SyntaxNode, names: &mut Vec<(String, ByteRange)>) {
    let entries = map_entries(map);
    let entry = |name: &str| {
        entries
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_slice())
    };
    let (Some(property), Some(values)) = (entry("property"), entry("values")) else {
        return;
    };
    let class = entry("class").unwrap_or(property);
    let Some((name, range)) = class.first().and_then(word) else {
        // The class is computed.
        names.push((ANY.to_string(), map.text_range().into()));
        return;
    };
    if name != "null" {
        names.push((format!("{name}{INFIX}"), range));
        return;
    }
    // The keys of the values are the whole names.
    let keys: Vec<(String, ByteRange)> = match values.first() {
        Some(NodeOrToken::Node(node)) if node.kind() == SCSS_PARENTHESIZED => {
            keys(node).iter().filter_map(word).collect()
        }
        _ => values.iter().filter_map(word).collect(),
    };
    if keys.is_empty() {
        names.push((ANY.to_string(), range));
    }
    names.extend(keys);
}

/// The keys of a map with the elements of their values.
fn map_entries(map: &SyntaxNode) -> Vec<(String, Vec<SyntaxElement>)> {
    let mut result = Vec::new();
    for entry in split_entries(map) {
        let Some(colon) = entry.iter().position(|element| element.kind() == TK_COLON) else {
            continue;
        };
        if let Some((key, _)) = entry.first().and_then(word) {
            result.push((key, entry[colon + 1..].to_vec()));
        }
    }
    result
}

fn keys(map: &SyntaxNode) -> Vec<SyntaxElement> {
    split_entries(map)
        .into_iter()
        .filter_map(|entry| entry.into_iter().next())
        .collect()
}

fn split_entries(map: &SyntaxNode) -> Vec<Vec<SyntaxElement>> {
    let elements: Vec<SyntaxElement> = map
        .children_with_tokens()
        .filter(|element| !element.kind().is_trivia())
        .collect();
    // Without the parentheses.
    let inner = elements.get(1..).unwrap_or_default();
    let inner = inner.split_last().map_or(inner, |(_, inner)| inner);
    inner
        .split(|element| element.kind() == TK_COMMA)
        .map(<[SyntaxElement]>::to_vec)
        .collect()
}

/// An identifier or a string without its quotes.
fn word(element: &SyntaxElement) -> Option<(String, ByteRange)> {
    match element {
        NodeOrToken::Token(token) if token.kind() == TK_IDENTIFIER => {
            Some((token.text().to_owned(), token.text_range().into()))
        }
        NodeOrToken::Node(node) if node.kind() == SCSS_STRING => {
            let token = scssquery::string_token(node)?;
            Some((
                token.text().trim_matches(['"', '\'']).to_owned(),
                token.text_range().into(),
            ))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(occurrences: Vec<ClassOccurrence>, source: &str) -> Vec<String> {
        occurrences
            .into_iter()
            .map(|found| {
                let text = &source[found.range.start as usize..found.range.end as usize];
                format!("{} = {text}", found.name)
            })
            .collect()
    }

    #[test]
    fn extends_name_classes_and_placeholders() {
        let source = ".a { @extend .btn; @extend %card !optional; @extend .b, .c; @extend .d:hover; @extend .x-#{$i}; @extend a; @extend .sm\\:up; @extend .; @extend % }";
        let root = swlsp_parser_scss::parse(source).root();
        let targets = extend_targets("a.scss", &root);
        let optional: Vec<&str> = targets
            .iter()
            .filter(|target| target.optional)
            .map(|target| target.occurrence.name.as_str())
            .collect();
        assert_eq!(optional, ["%card"]);
        assert_eq!(
            names(
                targets
                    .into_iter()
                    .map(|target| target.occurrence)
                    .collect(),
                source
            ),
            [
                "btn = btn",
                "%card = %card",
                "b = b",
                "c = c",
                "d = d",
                "sm:up = sm\\:up"
            ]
        );
        assert!(extend_targets("a.twig", &root).is_empty());
    }

    #[test]
    fn placeholders_with_nested_suffixes() {
        let source = "%card, .x { &-title { } @media print { %deep { } } } @include a { %in { } }";
        let root = swlsp_parser_scss::parse(source).root();
        assert_eq!(
            names(placeholder_declarations("a.scss", &root), source),
            [
                "%card = %card",
                "%card-title = &-title",
                "%deep = %deep",
                "%in = %in"
            ]
        );
    }

    #[test]
    fn generated_class_names_are_patterns() {
        let source = ".btn-#{$color} { &-lg { } }
.col#{$infix}-#{$i} { }
.plain { .other & { &__x { } } #{$self}__y, #{&}--z { } #{$self} { } }
@mixin m { &__title { } }
$self: '.from-string';
@at-root .root#{$i} { }
.navbar { &#{$infix} { } }";
        let root = swlsp_parser_scss::parse(source).root();
        assert_eq!(
            names(generated_classes("a.scss", &root), source),
            [
                "btn-* = btn-#{$color}",
                "btn-*-lg = &-lg",
                "col~-* = col#{$infix}-#{$i}",
                "plain__x = &__x",
                "*__y = #{$self}__y",
                "plain--z = #{&}--z",
                "*__title = &__title",
                "root* = root#{$i}",
                "navbar~ = &#{$infix}",
                "from-string = '.from-string'",
            ]
        );
    }

    #[test]
    fn bootstrap_utilities_are_read_from_their_map() {
        let source = r#"$utilities: map-merge((
  "visibility": (property: visibility, class: null, values: (visible: visible, invisible: hidden)),
  "display": (property: display, class: d, values: block none),
  "margin": (property: margin-top margin-bottom, values: $spacers),
  "float": (class: null, property: float, values: start end),
), $utilities);"#;
        let root = swlsp_parser_scss::parse(source).root();
        assert_eq!(
            names(generated_classes("a.scss", &root), source),
            [
                "visible = visible",
                "invisible = invisible",
                "d~ = d",
                "margin-top~ = margin-top",
                "start = start",
                "end = end",
            ]
        );
        let generator = ".#{$class + $infix} { } .is-#{$x} { }";
        let root = swlsp_parser_scss::parse(generator).root();
        let path = "/p/bootstrap/scss/mixins/_utilities.scss";
        assert_eq!(
            names(generated_classes(path, &root), generator),
            ["is-* = is-#{$x}"]
        );
    }

    #[test]
    fn patterns_match_the_names_they_generate() {
        for (pattern, name, expected) in [
            ("btn-*", "btn-primary", true),
            ("btn-*", "btn", false),
            ("col~-*", "col-12", true),
            ("col~-*", "col-xl-9", true),
            ("col~-*", "column-12", false),
            ("d~", "d", true),
            ("d~", "d-none", true),
            ("d~", "dnone", false),
            ("*__title", "card__title", true),
            ("*__title", "card__titles", false),
            ("a*b*c", "a1b2c", true),
            ("a*b*c", "a1c", false),
            ("ü*", "üx", true),
            ("*", "x", true),
        ] {
            assert_eq!(
                matches_generated(pattern, name),
                expected,
                "{pattern} {name}"
            );
        }
    }
}
