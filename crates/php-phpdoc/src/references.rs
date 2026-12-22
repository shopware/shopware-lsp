use crate::{LogicalLineScanner, split_tag, split_type_and_variable};

/// Visits the lexical names referenced by a PHPDoc comment, including
/// annotation classes and newer type syntax which the type algebra might not
/// understand. Unknown tags are handled conservatively rather than deleting
/// their imports.
pub fn visit_reference_names(source: &str, mut visit: impl FnMut(&str)) {
    let mut lines = LogicalLineScanner::new(source);
    while let Some(line) = lines.next_line() {
        visit_inline_references(&line, &mut visit);
        if !line.starts_with('@') {
            continue;
        }
        let (tag, value) = split_tag(&line);
        let annotation = tag.contains('\\') || tag.contains('(');
        let value = match tag_type_kind(&tag) {
            Some(TagTypeKind::Variable) => split_type_and_variable(value).0,
            Some(TagTypeKind::Description) => {
                let mut state = TypeScanState::default();
                scan_type_segment(value, &mut state, false)
            }
            Some(TagTypeKind::Template) => {
                let mut state = TypeScanState::default();
                template_type_segment(value, &mut state)
            }
            None => value,
        };
        visit_doc_names(
            tag.strip_prefix('@').unwrap_or(&tag),
            &mut visit,
            annotation,
        );
        visit_doc_names(value, &mut visit, annotation);
    }
}

/// The class of an inline `{@see Name}`, `{@see Name::member()}` or
/// `{@link Name}`, wherever it stands in the text.
fn visit_inline_references(line: &str, visit: &mut dyn FnMut(&str)) {
    let mut rest = line;
    while let Some(start) = rest.find("{@") {
        rest = &rest[start + 2..];
        let Some(target) = ["see", "link", "uses"]
            .iter()
            .find_map(|tag| rest.strip_prefix(tag))
            .and_then(|after| after.strip_prefix([' ', '\t']))
        else {
            continue;
        };
        let target = target.trim_start();
        let end = target
            .find(|character: char| {
                !(character.is_alphanumeric() || character == '_' || character == '\\')
            })
            .unwrap_or(target.len());
        let name = &target[..end];
        // A URL (`{@link https://…}`) or a member of the current class
        // (`{@see self::run()}`) names no import.
        let follows = &target[end..];
        if !name.is_empty() && !follows.starts_with("://") {
            visit(name);
        }
    }
}

fn visit_doc_names<'a>(text: &'a str, visit: &mut dyn FnMut(&'a str), quoted_names: bool) {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let current = bytes[index];
        if current == b'\'' || current == b'"' {
            index += 1;
            let start = index;
            while index < bytes.len() {
                if bytes[index] == b'\\' {
                    index += 2;
                    continue;
                }
                if bytes[index] == current {
                    if quoted_names && let Some(quoted) = text.get(start..index) {
                        visit_doc_names(quoted, visit, false);
                    }
                    index += 1;
                    break;
                }
                index += 1;
            }
            continue;
        }
        if current == b'$' {
            index += 1;
            while index < bytes.len() && doc_name_byte(bytes[index]) {
                index += 1;
            }
            continue;
        }
        if !doc_name_byte(current) || current.is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && doc_name_byte(bytes[index]) {
            index += 1;
        }
        if let Some(name) = text.get(start..index) {
            visit(name);
        }
    }
}

fn doc_name_byte(value: u8) -> bool {
    value == b'\\' || value == b'_' || value >= 0x80 || value.is_ascii_alphanumeric()
}

#[derive(Clone, Copy)]
enum TagTypeKind {
    Variable,
    Description,
    Template,
}

fn tag_type_kind(tag: &str) -> Option<TagTypeKind> {
    Some(match tag {
        "@param"
        | "@phpstan-param"
        | "@psalm-param"
        | "@param-out"
        | "@phpstan-param-out"
        | "@psalm-param-out"
        | "@var"
        | "@phpstan-var"
        | "@psalm-var"
        | "@property"
        | "@property-read"
        | "@property-write"
        | "@phpstan-property"
        | "@phpstan-property-read"
        | "@phpstan-property-write"
        | "@psalm-property"
        | "@psalm-property-read"
        | "@psalm-property-write" => TagTypeKind::Variable,
        "@return"
        | "@phpstan-return"
        | "@psalm-return"
        | "@throws"
        | "@phpstan-throws"
        | "@psalm-throws"
        | "@extends"
        | "@implements"
        | "@use"
        | "@phpstan-extends"
        | "@phpstan-implements"
        | "@phpstan-use"
        | "@psalm-extends"
        | "@psalm-implements"
        | "@psalm-use"
        | "@mixin" => TagTypeKind::Description,
        "@template"
        | "@phpstan-template"
        | "@psalm-template"
        | "@template-covariant"
        | "@phpstan-template-covariant"
        | "@psalm-template-covariant"
        | "@template-contravariant"
        | "@phpstan-template-contravariant"
        | "@psalm-template-contravariant" => TagTypeKind::Template,
        _ => return None,
    })
}

#[derive(Default)]
struct TypeScanState {
    depth: usize,
    quote: Option<char>,
    prev_non_space: Option<u8>,
    after_callable_colon: bool,
}

/// Extracts the type portion of `source` on one physical line, updating
/// delimiter nesting state so multi-line shapes and generics can continue on
/// subsequent physical lines without losing source slice offsets.
fn scan_type_segment<'a>(
    source: &'a str,
    state: &mut TypeScanState,
    allow_default: bool,
) -> &'a str {
    for (index, value) in source.char_indices() {
        if let Some(open) = state.quote {
            if value == open {
                state.quote = None;
            }
            continue;
        }
        match value {
            '\'' | '"' => {
                state.quote = Some(value);
                state.prev_non_space = Some(value as u8);
                state.after_callable_colon = false;
            }
            '<' | '{' | '(' | '[' => {
                state.depth += 1;
                state.prev_non_space = Some(value as u8);
                state.after_callable_colon = false;
            }
            '>' | '}' | ')' | ']' => {
                state.depth = state.depth.saturating_sub(1);
                state.prev_non_space = Some(value as u8);
                state.after_callable_colon = false;
            }
            ' ' | '\t' if state.depth == 0 => {
                let rest = source[index..].trim_start();
                let continues = matches!(state.prev_non_space, Some(b'|' | b'&'))
                    || state.after_callable_colon
                    || rest.starts_with('|')
                    || rest.starts_with('&')
                    || (state.prev_non_space == Some(b')') && rest.starts_with(':'))
                    || (allow_default
                        && (state.prev_non_space == Some(b'=') || rest.starts_with('=')));
                if !continues {
                    return source[..index].trim();
                }
            }
            ':' if state.depth == 0 => {
                state.after_callable_colon = state.prev_non_space == Some(b')');
                state.prev_non_space = Some(b':');
            }
            _ if !value.is_whitespace() => {
                state.after_callable_colon = false;
                state.prev_non_space = if value.is_ascii() {
                    Some(value as u8)
                } else {
                    Some(b'a')
                };
            }
            _ => {}
        }
    }
    source.trim()
}

fn template_type_segment<'a>(value: &'a str, state: &mut TypeScanState) -> &'a str {
    let trimmed = value.trim();
    let Some(split) = trimmed.find([' ', '\t']) else {
        return "";
    };
    let rest = trimmed[split..].trim_start();
    if let Some(after_of) = rest
        .get(..2)
        .filter(|prefix| prefix.eq_ignore_ascii_case("of"))
        .and_then(|_| rest.get(2..))
        .filter(|tail| tail.starts_with([' ', '\t']))
    {
        return scan_type_segment(after_of.trim_start(), state, true);
    }
    if let Some(after_eq) = rest.strip_prefix('=') {
        return scan_type_segment(after_eq.trim_start(), state, false);
    }
    ""
}

fn variable_type_segment<'a>(value: &'a str, state: &mut TypeScanState) -> &'a str {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (index, ch) in value.char_indices() {
        if let Some(open) = quote {
            if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '<' | '{' | '(' | '[' => depth += 1,
            '>' | '}' | ')' | ']' => depth = depth.saturating_sub(1),
            '$' if depth == 0 => {
                let type_text = value[..index].trim();
                let type_text = type_text.strip_suffix("...").unwrap_or(type_text).trim();
                return type_text.strip_suffix('&').unwrap_or(type_text).trim();
            }
            _ => {}
        }
    }
    scan_type_segment(value, state, false)
}

fn visit_type_slice<'a>(ty: &'a str, visit: &mut dyn FnMut(&'a str)) {
    visit_doc_names(
        ty,
        &mut |name| {
            let start = name.as_ptr() as usize - ty.as_ptr() as usize;
            let after = ty[start + name.len()..].trim_start();
            if (!after.starts_with(':') || after.starts_with("::"))
                && !after.starts_with("?:")
                && !ty[..start].ends_with("::")
            {
                visit(name);
            }
        },
        false,
    );
}

/// Visits names in type positions as slices of the original comment, so
/// rewrites never have to find a name in free-form description text.
pub fn visit_type_names<'a>(source: &'a str, mut visit: impl FnMut(&'a str)) {
    let mut scanner = LogicalLineScanner::new(source);
    while let Some(line) = scanner.next_physical() {
        if !line.starts_with('@') {
            continue;
        }
        let (tag, value) = split_tag(line);
        let Some(kind) = tag_type_kind(&tag) else {
            continue;
        };
        let mut state = TypeScanState::default();
        let first = match kind {
            TagTypeKind::Variable => variable_type_segment(value, &mut state),
            TagTypeKind::Description => scan_type_segment(value, &mut state, false),
            TagTypeKind::Template => template_type_segment(value, &mut state),
        };
        visit_type_slice(first, &mut visit);
        let allow_default = matches!(kind, TagTypeKind::Template);
        while state.depth > 0 {
            let Some(next) = scanner.next_physical() else {
                break;
            };
            if next.starts_with('@') {
                scanner.push_back(next);
                break;
            }
            let segment = scan_type_segment(next, &mut state, allow_default);
            visit_type_slice(segment, &mut visit);
        }
    }
}
