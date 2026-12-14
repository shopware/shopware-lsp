//! Administration symbol identities and persisted usage sets.

use crate::*;

string_enum! {
    pub enum AdminSymbolKind {
        Component => "component",
        Service => "service",
        Store => "store",
        StoreMember => "store_member",
        Privilege => "privilege",
        Mixin => "mixin",
        Directive => "directive",
        Filter => "filter",
        CmsElement => "cms_element",
        CmsBlock => "cms_block",
        Module => "module",
        ModuleRoute => "module_route",
        ComponentProp => "component_prop",
        ComponentEvent => "component_event",
        ComponentModel => "component_model",
        ComponentSlot => "component_slot",
        ComponentMember => "component_member",
        EventBusEvent => "event_bus_event",
    }
}

/// Reserved owner for template usages whose concrete component is inferred
/// from a dynamic selector at query time. NUL is not a valid tag character.
pub(crate) const ADMIN_DYNAMIC_COMPONENT_USAGE_OWNER: &str = "\x00dynamic-component";

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct AdminSymbolTarget {
    pub kind: AdminSymbolKind,
    pub owner: String,
    pub name: String,
}

/// A static registry lookup such as
/// `Component.getComponentRegistry().get('sw-card')`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JavaScriptRegistryReference {
    pub target: AdminSymbolTarget,
    pub operation: String,
}

/// A persisted source range in UTF-16 line/character coordinates plus
/// occurrence metadata.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct AdminSourceRange {
    pub start_line: u32,
    pub start_character: u32,
    pub end_line: u32,
    pub end_character: u32,
    pub declaration: bool,
    pub identifier: bool,
    pub name_style: AdminNameStyle,
    pub dynamic_component_selector: String,
    pub dynamic_router_view: bool,
}

/// Persisted as its `u8` discriminant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AdminNameStyle {
    #[default]
    Exact,
    Camel,
    Shorthand,
}

impl Serialize for AdminNameStyle {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_u8(*self as u8)
    }
}

impl<'de> Deserialize<'de> for AdminNameStyle {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        Ok(match u8::deserialize(deserializer)? {
            1 => Self::Camel,
            2 => Self::Shorthand,
            _ => Self::Exact,
        })
    }
}

/// All occurrences of one symbol in one source file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdminUsageSet {
    pub kind: AdminSymbolKind,
    pub owner: String,
    pub name: String,
    pub file_path: String,
    pub occurrences: Vec<AdminSourceRange>,
}

const COMPACT_USAGES_VERSION: u8 = 1;
const FLAG_DECLARATION: u8 = 1 << 0;
const FLAG_IDENTIFIER: u8 = 1 << 1;
const FLAG_DYNAMIC_ROUTER_VIEW: u8 = 1 << 2;
const FLAG_NAME_STYLE_SHIFT: u8 = 3;
const FLAG_NAME_STYLE_MASK: u8 = 0b11 << FLAG_NAME_STYLE_SHIFT;
const FLAG_HAS_SELECTOR: u8 = 1 << 5;
const FLAG_MULTILINE: u8 = 1 << 6;
const FLAG_CHAR_DELTA: u8 = 1 << 7;

/// Compact binary encoding of one file's occurrences for a single admin usage
/// key. The repository key and SQLite `paths` table already carry `kind`,
/// `owner`, `name`, and `file_path`, so only the occurrence list is stored.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CompactAdminUsages(Vec<u8>);

impl CompactAdminUsages {
    pub fn encode(occurrences: &[AdminSourceRange]) -> Self {
        let mut out = Vec::with_capacity(2 + occurrences.len() * 7);
        out.push(COMPACT_USAGES_VERSION);
        write_var_u32(&mut out, occurrences.len() as u32);
        for range in occurrences {
            let mut flags =
                ((range.name_style as u8) << FLAG_NAME_STYLE_SHIFT) & FLAG_NAME_STYLE_MASK;
            if range.declaration {
                flags |= FLAG_DECLARATION;
            }
            if range.identifier {
                flags |= FLAG_IDENTIFIER;
            }
            if range.dynamic_router_view {
                flags |= FLAG_DYNAMIC_ROUTER_VIEW;
            }
            if !range.dynamic_component_selector.is_empty() {
                flags |= FLAG_HAS_SELECTOR;
            }
            let multiline = range.end_line != range.start_line;
            let char_delta = !multiline && range.end_character >= range.start_character;
            if multiline {
                flags |= FLAG_MULTILINE;
            } else if char_delta {
                flags |= FLAG_CHAR_DELTA;
            }
            out.push(flags);
            write_var_u32(&mut out, range.start_line);
            write_var_u32(&mut out, range.start_character);
            if multiline {
                write_var_u32(&mut out, range.end_line);
                write_var_u32(&mut out, range.end_character);
            } else if char_delta {
                write_var_u32(&mut out, range.end_character - range.start_character);
            } else {
                write_var_u32(&mut out, range.end_character);
            }
            if !range.dynamic_component_selector.is_empty() {
                let bytes = range.dynamic_component_selector.as_bytes();
                write_var_u32(&mut out, bytes.len() as u32);
                out.extend_from_slice(bytes);
            }
        }
        Self(out)
    }

    pub fn decode(&self) -> Vec<AdminSourceRange> {
        let bytes = self.0.as_slice();
        let mut cursor = 0usize;
        if bytes.first() != Some(&COMPACT_USAGES_VERSION) {
            return Vec::new();
        }
        cursor += 1;
        let Some(count) = read_var_u32(bytes, &mut cursor) else {
            return Vec::new();
        };
        let mut occurrences = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let Some(&flags) = bytes.get(cursor) else {
                return Vec::new();
            };
            cursor += 1;
            let Some(start_line) = read_var_u32(bytes, &mut cursor) else {
                return Vec::new();
            };
            let Some(start_character) = read_var_u32(bytes, &mut cursor) else {
                return Vec::new();
            };
            let (end_line, end_character) = if flags & FLAG_MULTILINE != 0 {
                let Some(end_line) = read_var_u32(bytes, &mut cursor) else {
                    return Vec::new();
                };
                let Some(end_character) = read_var_u32(bytes, &mut cursor) else {
                    return Vec::new();
                };
                (end_line, end_character)
            } else if flags & FLAG_CHAR_DELTA != 0 {
                let Some(delta) = read_var_u32(bytes, &mut cursor) else {
                    return Vec::new();
                };
                (start_line, start_character.saturating_add(delta))
            } else {
                let Some(end_character) = read_var_u32(bytes, &mut cursor) else {
                    return Vec::new();
                };
                (start_line, end_character)
            };
            let dynamic_component_selector = if flags & FLAG_HAS_SELECTOR != 0 {
                let Some(len) = read_var_u32(bytes, &mut cursor) else {
                    return Vec::new();
                };
                let end = cursor.saturating_add(len as usize);
                let Some(slice) = bytes.get(cursor..end) else {
                    return Vec::new();
                };
                cursor = end;
                String::from_utf8_lossy(slice).into_owned()
            } else {
                String::new()
            };
            let name_style = match (flags & FLAG_NAME_STYLE_MASK) >> FLAG_NAME_STYLE_SHIFT {
                1 => AdminNameStyle::Camel,
                2 => AdminNameStyle::Shorthand,
                _ => AdminNameStyle::Exact,
            };
            occurrences.push(AdminSourceRange {
                start_line,
                start_character,
                end_line,
                end_character,
                declaration: flags & FLAG_DECLARATION != 0,
                identifier: flags & FLAG_IDENTIFIER != 0,
                name_style,
                dynamic_component_selector,
                dynamic_router_view: flags & FLAG_DYNAMIC_ROUTER_VIEW != 0,
            });
        }
        occurrences
    }
}

fn write_var_u32(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn read_var_u32(bytes: &[u8], cursor: &mut usize) -> Option<u32> {
    let mut value = 0u32;
    let mut shift = 0u32;
    loop {
        let byte = *bytes.get(*cursor)?;
        *cursor += 1;
        value |= u32::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
        shift += 7;
        if shift >= 35 {
            return None;
        }
    }
}

impl Serialize for CompactAdminUsages {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_bytes(&self.0)
    }
}

impl<'de> Deserialize<'de> for CompactAdminUsages {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = CompactAdminUsages;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("compact admin usage bytes")
            }

            fn visit_bytes<E: serde::de::Error>(
                self,
                v: &[u8],
            ) -> std::result::Result<Self::Value, E> {
                Ok(CompactAdminUsages(v.to_vec()))
            }

            fn visit_byte_buf<E: serde::de::Error>(
                self,
                v: Vec<u8>,
            ) -> std::result::Result<Self::Value, E> {
                Ok(CompactAdminUsages(v))
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut bytes = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                while let Some(byte) = seq.next_element::<u8>()? {
                    bytes.push(byte);
                }
                Ok(CompactAdminUsages(bytes))
            }
        }
        deserializer.deserialize_bytes(Visitor)
    }
}

pub fn admin_usage_key(kind: AdminSymbolKind, owner: &str, name: &str) -> String {
    format!("{}\x00{}\x00{}", kind.as_str(), owner, name)
}

/// Resolves the filter behind a callable expression: an immediate
/// `getByName` lookup or a lexically visible `const` bound to one.
pub fn javascript_filter_name_for_callee(callee: &SyntaxNode) -> Option<String> {
    if let Some(name) = javascript_filter_lookup_name(callee) {
        return Some(name);
    }
    let identifier = jsquery::identifier_text(callee).unwrap_or_default();
    if identifier.is_empty() || callee.kind() != jssyntax::JS_IDENTIFIER {
        return None;
    }
    let root = callee.ancestors().last().unwrap_or_else(|| callee.clone());
    let expression = visible_javascript_const_initializer(callee, &identifier, &root)?;
    let parsed = swlsp_parser_js::parse(&expression).root();
    javascript_filter_lookup_name(&parsed)
}

pub(crate) fn visible_javascript_const_initializer(
    use_node: &SyntaxNode,
    identifier: &str,
    root: &SyntaxNode,
) -> Option<String> {
    visible_javascript_const_initializer_indexed(use_node, identifier, root, None)
}

pub(crate) fn visible_javascript_const_initializer_indexed(
    use_node: &SyntaxNode,
    identifier: &str,
    root: &SyntaxNode,
    analysis: Option<&JavaScriptDocumentAnalysis>,
) -> Option<String> {
    visible_javascript_const_declaration_indexed(use_node, identifier, root, analysis)
        .map(|(_, expression)| expression)
}

/// The closest visible earlier `const` declaration of `identifier` in the
/// same function scope, with its initializer expression.
pub(crate) fn visible_javascript_const_declaration(
    use_node: &SyntaxNode,
    identifier: &str,
    root: &SyntaxNode,
) -> Option<(SyntaxNode, String)> {
    visible_javascript_const_declaration_indexed(use_node, identifier, root, None)
}

pub(crate) fn visible_javascript_const_declaration_indexed(
    use_node: &SyntaxNode,
    identifier: &str,
    root: &SyntaxNode,
    analysis: Option<&JavaScriptDocumentAnalysis>,
) -> Option<(SyntaxNode, String)> {
    if !is_static_vue_identifier(identifier) {
        return None;
    }
    let use_function = closest_javascript_function_scope(use_node);
    let use_blocks = visible_javascript_block_scopes(use_node, use_function.as_ref());
    let use_start = use_node.range_trimmed_trivia().start();
    let mut best_depth = use_blocks.len() + 1;
    let mut best_start = TextSize::from(0);
    let mut best: Option<(SyntaxNode, String)> = None;
    let declarations = match analysis {
        Some(analysis) => analysis.nodes(&[jssyntax::JS_VARIABLE_DECLARATION]),
        None => jsquery::nodes(root, &[jssyntax::JS_VARIABLE_DECLARATION]),
    };
    for declaration in declarations {
        let initializer = match analysis {
            Some(analysis) => analysis.const_initializer(&declaration),
            None => direct_component_const_initializer(&declaration.text_string()),
        };
        let Some((name, expression)) = initializer else {
            continue;
        };
        if name != identifier || closest_javascript_function_scope(&declaration) != use_function {
            continue;
        }
        let start = declaration.range_trimmed_trivia().start();
        if start >= use_start {
            continue;
        }
        let block = closest_javascript_block_scope(&declaration, use_function.as_ref());
        let depth = match block {
            Some(block) => match use_blocks.get(&block) {
                Some(&depth) => depth,
                None => continue,
            },
            None => use_blocks.len(),
        };
        if best.is_none() || depth < best_depth || (depth == best_depth && start > best_start) {
            best = Some((declaration.clone(), expression));
            best_depth = depth;
            best_start = start;
        }
    }
    best
}

fn javascript_filter_lookup_name(root: &SyntaxNode) -> Option<String> {
    jsquery::nodes(root, &[jssyntax::JS_STRING])
        .iter()
        .find_map(|literal| {
            let reference = javascript_registry_reference_at(literal)?;
            (reference.target.kind == AdminSymbolKind::Filter && reference.operation == "getByName")
                .then_some(reference.target.name)
        })
}
