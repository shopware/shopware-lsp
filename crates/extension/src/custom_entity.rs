//! Declarations scoped to a single app's Resources/entities.xml.
use serde::{Deserialize, Serialize};
use swlsp_parser_xml::query as xml;
use swlsp_syntax::{LineIndex, SyntaxNode, TextRange, TextSize, Tree};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomEntity {
    pub name: DeclaredName,
    pub fields: Vec<CustomEntityField>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeclaredName {
    pub value: String,
    pub line: u32,
    offset: u32,
}

impl DeclaredName {
    pub fn range(&self) -> TextRange {
        TextRange::at(self.offset.into(), TextSize::of(&self.value))
    }

    fn read(element: &SyntaxNode, lines: &LineIndex) -> Option<Self> {
        let token = xml::attribute_value_token(&xml::attribute(element, "name")?)?;
        let text = token.text();
        let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let value = text.strip_prefix(quote)?.strip_suffix(quote)?;
        if value.is_empty() {
            return None;
        }
        let offset = u32::from(token.text_range().start()) + 1;
        Some(Self {
            value: value.to_owned(),
            offset,
            line: lines.position(offset).0 + 1,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomEntityField {
    pub name: DeclaredName,
    pub kind: String,
    pub reference: Option<String>,
    pub translatable: bool,
    pub required_on_create: bool,
}

pub fn custom_entities(tree: &Tree) -> Vec<CustomEntity> {
    let Some(root) = xml::elements(&tree.root(), &["entities"])
        .into_iter()
        .next()
    else {
        return Vec::new();
    };
    let lines = LineIndex::new(tree.source_arc().clone());
    let mut entities = std::collections::BTreeMap::new();
    for entity in xml::child_elements(&root, &["entity"]) {
        let Some(name) = DeclaredName::read(&entity, &lines) else {
            continue;
        };
        let fields = xml::child_element(&entity, &["fields"])
            .into_iter()
            .flat_map(|fields| xml::child_elements(&fields, &[]))
            .filter_map(|field| {
                let attribute = |key| xml::attribute_value(&xml::attribute(&field, key)?);
                Some(CustomEntityField {
                    name: DeclaredName::read(&field, &lines)?,
                    kind: xml::element_name(&field)?,
                    reference: attribute("reference"),
                    required_on_create: matches!(
                        attribute("required").as_deref(),
                        Some("true" | "1")
                    ) && attribute("default").is_none(),
                    translatable: matches!(
                        attribute("translatable").as_deref(),
                        Some("true" | "1")
                    ),
                })
            })
            .collect();
        // Duplicates still identify ownership for app permissions but
        // cannot provide a unique schema or navigation target.
        entities
            .entry(name.value.clone())
            .and_modify(|e: &mut CustomEntity| e.fields.clear())
            .or_insert(CustomEntity { name, fields });
    }
    entities.into_values().collect()
}
