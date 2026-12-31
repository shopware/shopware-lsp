//! Compact TypeScript type index.

use std::sync::LazyLock;

use regex::Regex;

use crate::*;

pub static ADMIN_TYPE_DECLARATION_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u:\b)(interface|type)[\t\n\f\r ]+([A-Za-z_$][A-Za-z0-9_$]*)")
        .expect("valid regex")
});
static ADMIN_TYPE_IMPORT_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?ms)^[\t\n\f\r ]*import[\t\n\f\r ]+(.+?)[\t\n\f\r ]+from[\t\n\f\r ]+['"]([^'"]+)['"][\t\n\f\r ]*;?"#)
        .expect("valid regex")
});
static ADMIN_TYPE_CALL_EVENT_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\([\t\n\f\r ]*[A-Za-z_$][A-Za-z0-9_$]*[\t\n\f\r ]*:[\t\n\f\r ]*['"]([^'"]+)['"]"#)
        .expect("valid regex")
});

/// The compact TypeScript type context retained for one source file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdminTypeFile {
    pub file_path: String,
    pub imports: Vec<AdminTypeImport>,
    pub declarations: Vec<AdminTypeDeclaration>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdminTypeImport {
    pub local_name: String,
    pub imported_name: String,
    pub source: String,
}

/// A structural interface, type alias or class.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdminTypeDeclaration {
    pub name: String,
    pub file_path: String,
    pub line: u32,
    pub definition_range: AdminSourceRange,
    pub parameters: Vec<String>,
    pub members: Vec<TwigVueMember>,
    pub extends: Vec<String>,
    pub alias: String,
    pub interface: bool,
    pub open: bool,
    pub default: bool,
    /// A class or service only known where it is imported.
    pub module_value: bool,
    pub call_events: Vec<VueComponentEvent>,
}

/// The resolved structural view of a TypeScript expression. `complete` is
/// separate from `members`: partial shapes help completion but must not
/// drive typo diagnostics.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VueTypeShape {
    pub type_: String,
    pub members: Vec<TwigVueMember>,
    pub complete: bool,
}

fn admin_type_position(line_index: &LineIndex, offset: usize) -> u32 {
    line_index.position(offset as u32).0 + 1
}

/// Parses the structural declarations and imports of one source file.
pub fn parse_admin_type_file(
    file_path: &str,
    source: &str,
    line_index: Option<&LineIndex>,
) -> AdminTypeFile {
    let mut result = AdminTypeFile {
        file_path: file_path.to_owned(),
        imports: parse_admin_type_imports(source),
        declarations: Vec::new(),
    };
    let owned_index;
    let line_index = match line_index {
        Some(line_index) => line_index,
        None => {
            owned_index = LineIndex::new(source);
            &owned_index
        }
    };
    let bytes = source.as_bytes();
    for captures in ADMIN_TYPE_DECLARATION_PATTERN.captures_iter(source) {
        let (Some(whole), Some(kind), Some(name)) =
            (captures.get(0), captures.get(1), captures.get(2))
        else {
            continue;
        };
        if !admin_type_code_position(source, whole.start()) {
            continue;
        }
        let mut cursor = name.end();
        let (parameters, after_parameters) = parse_admin_type_parameters(source, cursor);
        cursor = after_parameters;
        let mut declaration = AdminTypeDeclaration {
            name: name.as_str().to_owned(),
            file_path: file_path.to_owned(),
            parameters,
            interface: kind.as_str() == "interface",
            ..Default::default()
        };
        declaration.line = admin_type_position(line_index, name.start());
        if declaration.interface {
            let Some(open) = index_admin_type_token(source, cursor, b'{') else {
                continue;
            };
            let header = source[cursor..open].trim();
            if let Some(extends) = header.strip_prefix("extends") {
                declaration.extends = split_admin_type_references(extends.trim(), b',');
            }
            declaration.members = admin_type_members(source, open, file_path, Some(line_index), 0);
            declaration.open = admin_object_type_has_index_signature(source, open);
            if let Some(close) = balanced_brace_end(source, open)
                && close > open
            {
                declaration.call_events =
                    admin_type_call_events(source, open, close + 1, file_path, Some(line_index));
            }
            result.declarations.push(declaration);
            continue;
        }

        let Some(equals) = index_admin_type_token(source, cursor, b'=') else {
            // Avoid treating `import { type Foo }` as a declaration.
            continue;
        };
        let end = admin_type_alias_end(source, equals + 1);
        let mut alias_start = equals + 1;
        while alias_start < end && is_ascii_space(bytes[alias_start]) {
            alias_start += 1;
        }
        declaration.alias = source
            .get(alias_start..end)
            .unwrap_or_default()
            .trim_end()
            .to_owned();
        declaration.call_events =
            admin_type_call_events(source, equals + 1, end, file_path, Some(line_index));
        let alias = declaration.alias.clone();
        for open in admin_top_level_object_starts(&alias) {
            let members =
                admin_type_members(&alias, open, file_path, Some(line_index), alias_start);
            declaration.members = merge_twig_vue_members(&declaration.members, &members);
        }
        result.declarations.push(declaration);
    }
    result
        .declarations
        .extend(parse_shopware_utility_value_declarations(
            file_path, source, line_index,
        ));
    result
}

/// The types and services a `.ts` or `.js` file declares. Without any of
/// them and without registered services the imports are left out, too.
pub fn parse_admin_script_types(
    file_path: &str,
    root: &SyntaxNode,
    source: &str,
    line_index: &LineIndex,
) -> AdminTypeFile {
    let mut result = if file_path.to_lowercase().ends_with(".ts") {
        parse_admin_type_file(file_path, source, Some(line_index))
    } else {
        AdminTypeFile {
            file_path: file_path.to_owned(),
            ..Default::default()
        }
    };
    let values = parse_javascript_value_declarations(root, source, file_path, line_index);
    if result.imports.is_empty() && (!values.is_empty() || registers_services(source)) {
        result.imports = parse_admin_type_imports(source);
    }
    result.declarations.extend(values);
    result
}

pub fn admin_type_call_events(
    source: &str,
    start: usize,
    end: usize,
    file_path: &str,
    line_index: Option<&LineIndex>,
) -> Vec<VueComponentEvent> {
    let mut result = Vec::new();
    if end <= start || end > source.len() {
        return result;
    }
    let Some(window) = source.get(start..end) else {
        return result;
    };
    for captures in ADMIN_TYPE_CALL_EVENT_PATTERN.captures_iter(window) {
        let (Some(whole), Some(name)) = (captures.get(0), captures.get(1)) else {
            continue;
        };
        let open = start + whole.start();
        if !admin_type_code_position(source, open) {
            continue;
        }
        let (name_start, name_end) = (start + name.start(), start + name.end());
        let Some(close) = matching_slot_delimiter(source, open, b'(', b')') else {
            continue;
        };
        if close < open || close >= end {
            continue;
        }
        let line = line_index.map_or(0, |line_index| admin_type_position(line_index, name_start));
        let name_range = match line_index {
            Some(line_index) => {
                source_range_at(line_index, name_start as u32, name_end as u32, false)
            }
            None => AdminSourceRange::default(),
        };
        let event = VueComponentEvent {
            name: name.as_str().to_owned(),
            type_: source[open..close + 1].trim().to_owned(),
            documentation: admin_type_field_documentation(source, open),
            file_path: file_path.to_owned(),
            line,
            name_range,
        };
        append_component_event(&mut result, event);
    }
    result
}

pub fn admin_type_members(
    source: &str,
    open: usize,
    file_path: &str,
    line_index: Option<&LineIndex>,
    base_offset: usize,
) -> Vec<TwigVueMember> {
    let fields = parse_type_declaration_fields(source, open);
    let mut result = Vec::with_capacity(fields.len());
    for field in &fields {
        if field.name.is_empty() {
            continue;
        }
        let mut line = 0;
        if let Some(line_index) = line_index
            && field.offset <= source.len()
        {
            line = admin_type_position(line_index, base_offset + field.offset);
        }
        let mut member = TwigVueMember {
            name: field.name.clone(),
            type_: field.value.trim().to_owned(),
            documentation: admin_type_field_documentation(source, field.offset),
            optional: field.optional,
            definition_path: file_path.to_owned(),
            definition_line: line,
            definition_range: match line_index {
                Some(line_index) => {
                    type_declaration_field_name_range(field, line_index, base_offset)
                }
                None => AdminSourceRange::default(),
            },
            ..Default::default()
        };
        if let Some(value_offset) = field.value_offset
            && member.type_.starts_with('{')
            && balanced_brace_end(&member.type_, 0) == Some(member.type_.len() - 1)
        {
            member.nested_members =
                admin_type_members(source, value_offset, file_path, line_index, base_offset);
            member.nested_complete = !admin_object_type_has_index_signature(source, value_offset);
        }
        result.push(member);
    }
    result.sort_by(|left, right| left.name.cmp(&right.name));
    result
}

pub fn admin_type_field_documentation(source: &str, offset: usize) -> String {
    let bytes = source.as_bytes();
    if offset == 0 || offset > bytes.len() {
        return String::new();
    }
    let mut end = offset;
    while end > 0 && is_ascii_space(bytes[end - 1]) {
        end -= 1;
    }
    if end < 2 || &bytes[end - 2..end] != b"*/" {
        return String::new();
    }
    let Some(start) = source[..end - 2].rfind("/**") else {
        return String::new();
    };
    parse_javascript_documentation(&source[start..end])
}

pub fn parse_admin_type_imports(source: &str) -> Vec<AdminTypeImport> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for captures in ADMIN_TYPE_IMPORT_PATTERN.captures_iter(source) {
        let (Some(whole), Some(specifier), Some(path)) =
            (captures.get(0), captures.get(1), captures.get(2))
        else {
            continue;
        };
        if !admin_type_code_position(source, whole.start()) {
            continue;
        }
        let path = path.as_str().trim();
        if path.is_empty() {
            continue;
        }
        let specifier = specifier.as_str().trim();
        let mut specifier = specifier.strip_prefix("type ").unwrap_or(specifier).trim();
        if let Some(open) = specifier.find('{') {
            if let Some(close) = matching_slot_delimiter(specifier, open, b'{', b'}')
                && close > open
            {
                for entry in split_slot_top_level(&specifier[open + 1..close], b',') {
                    let entry = entry.trim();
                    let entry = entry.strip_prefix("type ").unwrap_or(entry).trim();
                    let parts: Vec<&str> = entry.split_whitespace().collect();
                    if parts.is_empty() {
                        continue;
                    }
                    let imported = parts[0];
                    let mut local = parts[0];
                    if parts.len() >= 3 && parts[parts.len() - 2] == "as" {
                        local = parts[parts.len() - 1];
                    }
                    append_admin_type_import(&mut result, &mut seen, local, imported, path);
                }
            }
            specifier = specifier[..open].trim();
            specifier = specifier.strip_suffix(',').unwrap_or(specifier);
        }
        if specifier.starts_with('*') {
            let parts: Vec<&str> = specifier.split_whitespace().collect();
            if parts.len() >= 3 && parts[parts.len() - 2] == "as" {
                append_admin_type_import(&mut result, &mut seen, parts[parts.len() - 1], "*", path);
            }
            continue;
        }
        let default_name = specifier.trim();
        if !default_name.is_empty() {
            append_admin_type_import(&mut result, &mut seen, default_name, "default", path);
        }
    }
    result
}

pub fn append_admin_type_import(
    result: &mut Vec<AdminTypeImport>,
    seen: &mut HashSet<String>,
    local: &str,
    imported: &str,
    source: &str,
) {
    if local.is_empty() || source.is_empty() {
        return;
    }
    if !seen.insert(format!("{local}\x00{source}")) {
        return;
    }
    result.push(AdminTypeImport {
        local_name: local.to_owned(),
        imported_name: imported.to_owned(),
        source: source.to_owned(),
    });
}

/// Generic type parameters at `cursor`: `(parameters, cursor after them)`.
pub fn parse_admin_type_parameters(source: &str, cursor: usize) -> (Vec<String>, usize) {
    let bytes = source.as_bytes();
    let mut cursor = cursor;
    while cursor < bytes.len() && is_ascii_space(bytes[cursor]) {
        cursor += 1;
    }
    if cursor >= bytes.len() || bytes[cursor] != b'<' {
        return (Vec::new(), cursor);
    }
    let Some(close) = matching_slot_delimiter(source, cursor, b'<', b'>') else {
        return (Vec::new(), cursor);
    };
    let mut result = Vec::new();
    for parameter in split_slot_top_level(&source[cursor + 1..close], b',') {
        if let Some(name) = parameter.split_whitespace().next()
            && is_admin_type_identifier(name)
        {
            result.push(name.to_owned());
        }
    }
    (result, close + 1)
}

pub fn index_admin_type_token(source: &str, cursor: usize, token: u8) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut state = DeclarationScanState::default();
    let mut index = cursor;
    while index < bytes.len() {
        state.consume(source.as_bytes(), &mut index);
        if !state.in_literal_or_comment() {
            if bytes[index] == token {
                return Some(index);
            }
            if bytes[index] == b';' || bytes[index] == b'\n' && token == b'=' {
                return None;
            }
        }
        index += 1;
    }
    None
}

pub fn admin_type_alias_end(source: &str, start: usize) -> usize {
    let bytes = source.as_bytes();
    let mut state = DeclarationScanState::default();
    let mut angles = 0usize;
    let mut index = start;
    while index < bytes.len() {
        state.consume(source.as_bytes(), &mut index);
        if !state.in_literal_or_comment() {
            match bytes[index] {
                b'{' => state.braces += 1,
                b'}' => {
                    if state.braces > 0 {
                        state.braces -= 1;
                    }
                }
                b'(' => state.parens += 1,
                b')' => {
                    if state.parens > 0 {
                        state.parens -= 1;
                    }
                }
                b'[' => state.brackets += 1,
                b']' => {
                    if state.brackets > 0 {
                        state.brackets -= 1;
                    }
                }
                b'<' => angles += 1,
                b'>' => angles = angles.saturating_sub(1),
                b';' if state.braces == 0
                    && state.parens == 0
                    && state.brackets == 0
                    && angles == 0 =>
                {
                    return index;
                }
                _ => {}
            }
        }
        index += 1;
    }
    bytes.len()
}

pub fn admin_top_level_object_starts(value: &str) -> Vec<usize> {
    let bytes = value.as_bytes();
    let mut result = Vec::new();
    let mut state = DeclarationScanState::default();
    let mut angles = 0usize;
    let mut index = 0;
    while index < bytes.len() {
        state.consume(value.as_bytes(), &mut index);
        if !state.in_literal_or_comment() {
            match bytes[index] {
                b'<' => angles += 1,
                b'>' => angles = angles.saturating_sub(1),
                b'{' => {
                    if state.braces == 0 && state.parens == 0 && state.brackets == 0 && angles == 0
                    {
                        result.push(index);
                        if let Some(close) = balanced_brace_end(value, index)
                            && close > index
                        {
                            index = close;
                        }
                    }
                }
                b'(' => state.parens += 1,
                b')' => {
                    if state.parens > 0 {
                        state.parens -= 1;
                    }
                }
                b'[' => state.brackets += 1,
                b']' if state.brackets > 0 => state.brackets -= 1,
                _ => {}
            }
        }
        index += 1;
    }
    result
}

pub fn split_admin_type_references(value: &str, separator: u8) -> Vec<String> {
    split_admin_type_top_level(value, separator)
        .into_iter()
        .map(|entry| entry.trim().to_owned())
        .filter(|entry| !entry.is_empty())
        .collect()
}

pub fn admin_type_code_position(source: &str, position: usize) -> bool {
    let mut state = DeclarationScanState::default();
    let mut index = 0;
    while index < position && index < source.len() {
        state.consume(source.as_bytes(), &mut index);
        index += 1;
    }
    !state.in_literal_or_comment()
}

pub fn is_admin_type_identifier(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || !is_slot_identifier_start(bytes[0]) {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|&byte| is_slot_identifier_continue(byte))
}

pub fn admin_type_import_candidates(file_path: &str, import_path: &str) -> Vec<String> {
    if import_path.is_empty()
        || !import_path.starts_with("./")
            && !import_path.starts_with("../")
            && !import_path.starts_with("src/")
    {
        return Vec::new();
    }
    let base = if import_path.starts_with("src/") {
        let normalized = filepath::to_slash(file_path);
        let marker = "/Resources/app/administration/";
        let Some(position) = normalized.find(marker) else {
            return Vec::new();
        };
        filepath::join(&[&normalized[..position + marker.len()], import_path])
    } else {
        filepath::join(&[&filepath::dir(file_path), import_path])
    };
    let base = filepath::clean(&base);
    if base.ends_with(".ts")
        || base.ends_with(".d.ts")
        || base.ends_with(".js")
        || base.ends_with(".vue")
    {
        return vec![base];
    }
    vec![
        format!("{base}.ts"),
        format!("{base}.d.ts"),
        format!("{base}.js"),
        format!("{base}.vue"),
        filepath::join(&[&base, "index.ts"]),
        filepath::join(&[&base, "index.d.ts"]),
        filepath::join(&[&base, "index.js"]),
        filepath::join(&[&base, "index.vue"]),
    ]
}

pub fn admin_type_string_literal(value: &str) -> String {
    let value = value.trim();
    let bytes = value.as_bytes();
    if bytes.len() < 2
        || bytes[0] != bytes[bytes.len() - 1]
        || !matches!(bytes[0], b'\'' | b'"' | b'`')
    {
        return String::new();
    }
    value[1..value.len() - 1].trim().to_owned()
}

pub fn admin_type_declaration_named<'a>(
    file: &'a AdminTypeFile,
    name: &str,
) -> Option<&'a AdminTypeDeclaration> {
    file.declarations
        .iter()
        .find(|declaration| declaration.name == name)
}

pub fn admin_type_default_declaration(file: &AdminTypeFile) -> Option<&AdminTypeDeclaration> {
    file.declarations
        .iter()
        .find(|declaration| declaration.default)
}

/// A (generic) named type: `(name, arguments)`; empty name when `value`
/// is not a (generic) named type.
pub fn parse_admin_named_type(value: &str) -> (String, Vec<String>) {
    let value = value.trim();
    if value.is_empty() {
        return (String::new(), Vec::new());
    }
    let bytes = value.as_bytes();
    let mut end = 0;
    while end < bytes.len() && (is_slot_identifier_continue(bytes[end]) || bytes[end] == b'.') {
        end += 1;
    }
    if end == bytes.len() && is_admin_type_qualified_identifier(value) {
        return (value.to_owned(), Vec::new());
    }
    if end == 0 || end >= bytes.len() || bytes[end] != b'<' {
        return (String::new(), Vec::new());
    }
    if matching_slot_delimiter(value, end, b'<', b'>') != Some(bytes.len() - 1) {
        return (String::new(), Vec::new());
    }
    (
        value[..end].to_owned(),
        split_admin_type_top_level(&value[end + 1..bytes.len() - 1], b','),
    )
}

pub fn is_admin_type_qualified_identifier(value: &str) -> bool {
    !value.is_empty() && value.split('.').all(is_admin_type_identifier)
}

pub fn admin_type_generic_inner(value: &str, wrapper: &str) -> Option<String> {
    if !value.starts_with(wrapper) || !value[wrapper.len()..].starts_with('<') {
        return None;
    }
    let open = wrapper.len();
    if matching_slot_delimiter(value, open, b'<', b'>') != Some(value.len() - 1) {
        return None;
    }
    Some(value[open + 1..value.len() - 1].trim().to_owned())
}

pub fn trim_admin_type_parentheses(value: &str) -> &str {
    let mut value = value;
    while value.len() >= 2
        && value.as_bytes()[0] == b'('
        && matching_slot_delimiter(value, 0, b'(', b')') == Some(value.len() - 1)
    {
        value = value[1..value.len() - 1].trim();
    }
    value
}

/// Splits `value` at top-level `separator` bytes, ignoring literals,
/// comments and nested brackets. Always returns at least one entry.
pub fn split_admin_type_top_level(value: &str, separator: u8) -> Vec<String> {
    let bytes = value.as_bytes();
    let mut result = Vec::new();
    let mut start = 0;
    let mut state = DeclarationScanState::default();
    let mut angles = 0usize;
    let mut index = 0;
    while index < bytes.len() {
        state.consume(value.as_bytes(), &mut index);
        if !state.in_literal_or_comment() {
            match bytes[index] {
                b'{' => state.braces += 1,
                b'}' => {
                    if state.braces > 0 {
                        state.braces -= 1;
                    }
                }
                b'(' => state.parens += 1,
                b')' => {
                    if state.parens > 0 {
                        state.parens -= 1;
                    }
                }
                b'[' => state.brackets += 1,
                b']' => {
                    if state.brackets > 0 {
                        state.brackets -= 1;
                    }
                }
                b'<' => angles += 1,
                b'>' => angles = angles.saturating_sub(1),
                _ => {}
            }
            if bytes[index] == separator
                && state.braces == 0
                && state.parens == 0
                && state.brackets == 0
                && angles == 0
            {
                result.push(lossy_slice(value, start, index).trim().to_owned());
                start = index + 1;
            }
        }
        index += 1;
    }
    result.push(lossy_slice(value, start, bytes.len()).trim().to_owned());
    result
}

/// A byte-range slice that tolerates non-boundary offsets (only possible for
/// non-ASCII separators, which callers never use).
fn lossy_slice(value: &str, start: usize, end: usize) -> String {
    match value.get(start..end) {
        Some(slice) => slice.to_owned(),
        None => String::from_utf8_lossy(&value.as_bytes()[start..end]).into_owned(),
    }
}

pub fn substitute_admin_type(value: &str, substitutions: &HashMap<String, String>) -> String {
    if substitutions.is_empty() || value.is_empty() {
        return value.to_owned();
    }
    let bytes = value.as_bytes();
    let mut builder = String::with_capacity(value.len());
    let mut index = 0;
    let mut literal_start = 0;
    while index < bytes.len() {
        if !is_slot_identifier_start(bytes[index]) {
            index += 1;
            continue;
        }
        builder.push_str(&value[literal_start..index]);
        let mut end = index + 1;
        while end < bytes.len() && is_slot_identifier_continue(bytes[end]) {
            end += 1;
        }
        let name = &value[index..end];
        match substitutions.get(name) {
            Some(replacement) if !replacement.is_empty() => builder.push_str(replacement),
            _ => builder.push_str(name),
        }
        index = end;
        literal_start = end;
    }
    builder.push_str(&value[literal_start..]);
    builder
}

pub fn substitute_vue_type_members(
    members: &[TwigVueMember],
    substitutions: &HashMap<String, String>,
) -> Vec<TwigVueMember> {
    members
        .iter()
        .map(|member| {
            let mut member = member.clone();
            member.type_ = substitute_admin_type(&member.type_, substitutions);
            member.nested_members =
                substitute_vue_type_members(&member.nested_members, substitutions);
            member
        })
        .collect()
}

pub fn union_vue_type_members(shapes: &[VueTypeShape]) -> Vec<TwigVueMember> {
    let mut result: Vec<TwigVueMember> = Vec::new();
    let mut positions: HashMap<String, usize> = HashMap::new();
    let mut presence: HashMap<String, usize> = HashMap::new();
    for shape in shapes {
        let mut seen = HashSet::with_capacity(shape.members.len());
        for member in &shape.members {
            if member.name.is_empty() || !seen.insert(member.name.as_str()) {
                continue;
            }
            *presence.entry(member.name.clone()).or_default() += 1;
            if let Some(&position) = positions.get(&member.name) {
                let existing = &mut result[position];
                if existing.documentation.is_empty() {
                    existing.documentation = member.documentation.clone();
                }
                existing.type_ = merge_vue_types(&[&existing.type_, &member.type_]);
                existing.optional = existing.optional || member.optional;
                continue;
            }
            positions.insert(member.name.clone(), result.len());
            result.push(member.clone());
        }
    }
    for member in &mut result {
        if presence.get(&member.name).copied().unwrap_or_default() < shapes.len() {
            member.type_ = merge_vue_types(&[&member.type_, "undefined"]);
            member.optional = true;
        }
    }
    result.sort_by(|left, right| left.name.cmp(&right.name));
    result
}

/// Unresolved, nullish and top types never provide a closed object shape.
pub fn admin_primitive_type(_value: &str) -> bool {
    false
}

pub fn admin_object_type_has_index_signature(value: &str, open: usize) -> bool {
    let bytes = value.as_bytes();
    if open >= bytes.len() || bytes[open] != b'{' {
        return false;
    }
    let Some(close) = balanced_brace_end(value, open) else {
        return false;
    };
    if close <= open {
        return false;
    }
    let mut state = SlotScanState::default();
    for index in open + 1..close {
        if state.top_level()
            && bytes[index] == b'['
            && let Some(bracket_close) = matching_slot_delimiter(value, index, b'[', b']')
            && bracket_close > index
            && bracket_close < close
        {
            let mut cursor = bracket_close + 1;
            while cursor < close && is_slot_space(bytes[cursor]) {
                cursor += 1;
            }
            if cursor < close && bytes[cursor] == b':' {
                return true;
            }
        }
        state.consume(bytes[index]);
    }
    false
}
