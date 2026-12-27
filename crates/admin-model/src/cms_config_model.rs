//! Shopping Experiences defaults shared with Storefront Twig. Keep imports
//! symbolic so changes to a constants file do not require reindexing users.
use std::sync::Arc;

use crate::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CmsBlock {
    pub name: String,
    pub path: String,
    pub live_source: Option<Arc<str>>,
    pub slots: BTreeMap<String, CmsBlockSlot>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CmsBlockSlot {
    pub element: String,
    pub range: TextRange,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CmsConfig {
    pub path: String,
    pub fields: Vec<CmsConfigField>,
    /// The source corresponding to the byte ranges of an unsaved definition.
    pub live_source: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsConfigField {
    pub name: String,
    pub range: TextRange,
    pub source_range: Option<TextRange>,
    pub value_range: Option<TextRange>,
    pub default_value: Option<String>,
    pub kind: CmsValueKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CmsValueKind {
    String,
    Integer,
    Float,
    Boolean,
    Array,
    Mixed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AdminCmsConfig {
    Inline(Vec<CmsConfigField>),
    Imported(AdminTypeImport),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigConstant {
    pub name: String,
    pub fields: Vec<CmsConfigField>,
}

pub fn key_range(property: &SyntaxNode) -> Option<TextRange> {
    let key = jsquery::property_name_node(property)?;
    match key.kind() {
        jssyntax::JS_STRING => js_string_content_range(&key),
        _ => Some(key.range_trimmed_trivia()),
    }
}

fn field(property: &SyntaxNode) -> Option<CmsConfigField> {
    let object = jsquery::property_value(property)?;
    let value = jsquery::property(&object, "value");
    let source = jsquery::property(&object, "source");
    if value.is_none() && source.is_none() {
        return None;
    }
    let expression = value.as_ref().and_then(jsquery::property_value);
    let kind = match expression.as_ref().map(SyntaxNode::kind) {
        Some(jssyntax::JS_STRING) => CmsValueKind::String,
        Some(jssyntax::JS_BOOLEAN) => CmsValueKind::Boolean,
        Some(jssyntax::JS_NUMBER) => {
            if expression.as_ref()?.text_string().contains(['.', 'e', 'E']) {
                CmsValueKind::Float
            } else {
                CmsValueKind::Integer
            }
        }
        Some(jssyntax::JS_ARRAY | jssyntax::JS_OBJECT) => CmsValueKind::Array,
        _ => CmsValueKind::Mixed,
    };
    let default_value = expression
        .filter(|node| {
            matches!(
                node.kind(),
                jssyntax::JS_BOOLEAN
                    | jssyntax::JS_NUMBER
                    | jssyntax::JS_STRING
                    | jssyntax::JS_NULL
            ) && u32::from(node.range_trimmed_trivia().len()) <= 80
        })
        .map(|node| node.text_string().trim().to_owned());
    Some(CmsConfigField {
        name: jsquery::property_name(property)?,
        range: key_range(property)?,
        source_range: source.as_ref().and_then(key_range),
        value_range: value.as_ref().and_then(key_range),
        kind,
        default_value,
    })
}

type Constants = HashMap<String, Vec<CmsConfigField>>;

fn fields(object: &SyntaxNode, constants: &Constants) -> Vec<CmsConfigField> {
    let mut fields = BTreeMap::new();
    for property in jsquery::properties(object) {
        let Some(key) = property.children().next() else {
            continue;
        };
        if !matches!(key.kind(), jssyntax::JS_IDENTIFIER | jssyntax::JS_STRING) {
            continue;
        }
        if property
            .children_with_tokens()
            .filter_map(SyntaxElement::into_token)
            .any(|t| t.kind() == jssyntax::TK_OPERATOR && t.text() == "...")
        {
            if let Some(name) = jsquery::identifier_text(&key)
                && let Some(spread) = constants.get(&name)
            {
                for field in spread {
                    fields.insert(field.name.clone(), field.clone());
                }
            }
        } else if let Some(field) = field(&property) {
            fields.insert(field.name.clone(), field);
        }
    }
    fields.into_values().collect()
}

fn binding_name(node: &SyntaxNode) -> Option<String> {
    let mut current = node.clone();
    while let Some(child) = current
        .children()
        .next()
        .filter(|child| child.kind() == jssyntax::JS_IDENTIFIER)
    {
        current = child;
    }
    jsquery::identifier_text(&current)
}

/// Only earlier top-level literal constants can contribute local spreads.
fn constants(root: &SyntaxNode) -> Constants {
    let mut constants = Constants::new();
    for declaration in root
        .children()
        .filter(|n| n.kind() == jssyntax::JS_VARIABLE_DECLARATION)
    {
        if !declaration
            .children_with_tokens()
            .filter_map(SyntaxElement::into_token)
            .any(|token| token.kind() == jssyntax::TK_KEYWORD && token.text() == "const")
        {
            continue;
        }
        let mut children = declaration.children();
        let Some(name) = children.next().as_ref().and_then(binding_name) else {
            continue;
        };
        let Some(object) = children.next().filter(|n| n.kind() == jssyntax::JS_OBJECT) else {
            continue;
        };
        let entries = fields(&object, &constants);
        if !entries.is_empty() {
            constants.insert(name, entries);
        }
    }
    constants
}

pub fn config_constants(root: &SyntaxNode, source: &str) -> BTreeMap<String, ConfigConstant> {
    if !source.contains("export")
        || !source.contains("const")
        || !(source.contains("value") || source.contains("source"))
    {
        return BTreeMap::new();
    }
    let mut local = constants(root);
    let mut exported = BTreeMap::new();
    if local.is_empty() {
        return exported;
    }
    // The JS tree keeps the export keyword immediately before a variable
    // declaration or a list of names. Private helpers can supply spreads,
    // but must not be visible as named imports.
    let mut publish = |name: String| {
        if let Some(fields) = local.remove(&name) {
            exported.insert(name.clone(), ConfigConstant { name, fields });
        }
    };
    for node in root.children() {
        if !node
            .last_token()
            .is_some_and(|t| t.kind() == jssyntax::TK_KEYWORD && t.text() == "export")
        {
            continue;
        }
        let Some(next) = node.next_sibling() else {
            continue;
        };
        let Some(first) = next.children().next() else {
            continue;
        };
        if next.kind() == jssyntax::JS_VARIABLE_DECLARATION {
            if let Some(name) = binding_name(&first) {
                publish(name);
            }
        } else if first.kind() == jssyntax::JS_OBJECT {
            for property in jsquery::properties(&first) {
                if let Some(name) = jsquery::property_name(&property) {
                    publish(name);
                }
            }
        }
    }
    exported
}

pub fn registration_config(
    root: &SyntaxNode,
    value: &SyntaxNode,
    lines: &LineIndex,
) -> Option<AdminCmsConfig> {
    if value.kind() == jssyntax::JS_OBJECT {
        let entries = fields(value, &constants(root));
        return (!entries.is_empty()).then_some(AdminCmsConfig::Inline(entries));
    }
    let name = jsquery::identifier_text(value)?;
    if let Some(entries) = constants(root).remove(&name) {
        return Some(AdminCmsConfig::Inline(entries));
    }
    parse_admin_type_imports(lines.source())
        .into_iter()
        .find(|import| import.local_name == name && import.imported_name != "default")
        .map(AdminCmsConfig::Imported)
}
