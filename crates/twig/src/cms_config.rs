//! The Administration owns the registrations. Only interactive Twig
//! requests use their defaults, since merchants can change them at runtime.
use crate::PhpAccessResolver;
use std::rc::Rc;
use std::sync::Arc;
use swlsp_php_types::{Kind, ShapeField, Type};
use swlsp_syntax::{SyntaxNode, TextRange};

pub trait CmsConfigProvider: Send + Sync {
    fn cms_block(&self, _name: &str) -> Option<crate::CmsBlock> {
        None
    }
    fn cms_config(&self, element: &str) -> Option<CmsConfig>;
}

pub struct CmsConfig {
    pub path: String,
    pub fields: Vec<CmsConfigField>,
    /// The source corresponding to the byte ranges of an unsaved definition.
    pub live_source: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CmsConfigField {
    pub name: String,
    pub range: TextRange,
    pub source_range: Option<TextRange>,
    pub value_range: Option<TextRange>,
    pub default_value: Option<String>,
    pub kind: CmsValueKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CmsValueKind {
    String,
    Integer,
    Float,
    Boolean,
    Array,
    Mixed,
}

impl CmsValueKind {
    pub fn ty(self) -> Type {
        match self {
            Self::String => Type::string(),
            Self::Integer => Type::int(),
            Self::Float => Type::float(),
            Self::Boolean => Type::bool(),
            Self::Array => Type::array(Type::array_key(), Type::mixed()),
            Self::Mixed => Type::mixed(),
        }
    }
}

const FIELD: &str = r"Shopware\Core\Content\Cms\DataResolver\FieldConfig";
const COLLECTION: &str = r"Shopware\Core\Content\Cms\DataResolver\FieldConfigCollection";

/// Keep the actual nodes alive for this request. Cloned types from a Twig
/// assignment retain their identity. A structurally equal, unrelated hash
/// or PHP FieldConfig must never navigate to this registration.
pub(crate) struct ConfigTypes {
    config: CmsConfig,
    raw: Type,
    collection: Type,
    elements: Type,
}

fn raw_entry(value: Type) -> Type {
    Type::array_shape(
        vec![
            ShapeField::new("source", Type::string()),
            ShapeField::new("value", value),
        ],
        true,
    )
}

impl ConfigTypes {
    fn new(config: CmsConfig, has_field_class: bool) -> Self {
        let raw = Type::array_shape(
            config
                .fields
                .iter()
                .map(|field| ShapeField::new(&field.name, raw_entry(field.kind.ty())))
                .collect(),
            true,
        );
        let elements = if has_field_class {
            Type::array_shape(
                config
                    .fields
                    .iter()
                    .map(|field| ShapeField::new(&field.name, Type::named(FIELD, vec![])))
                    .collect(),
                true,
            )
        } else {
            raw.clone()
        };
        Self {
            config,
            raw,
            elements,
            collection: Type::named(COLLECTION, vec![]),
        }
    }

    fn is_map(&self, ty: &Type) -> bool {
        self.raw.ptr_eq(ty) || self.elements.ptr_eq(ty)
    }

    fn entry(&self, receiver: &Type, name: &str) -> Option<(&CmsConfigField, Option<TextRange>)> {
        if self.is_map(receiver) {
            let field = self.config.fields.iter().find(|f| f.name == name)?;
            return Some((field, Some(field.range)));
        }
        if !matches!(name, "value" | "source") {
            return None;
        }
        for map in [&self.raw, &self.elements] {
            if let Some(entry) = map.fields().iter().find(|f| f.ty.ptr_eq(receiver)) {
                let field = self.config.fields.iter().find(|f| f.name == *entry.name)?;
                // Real FieldConfig objects still navigate to their PHP getters.
                let target = if receiver.name() == FIELD {
                    None
                } else if name == "value" {
                    field.value_range
                } else {
                    field.source_range
                };
                return Some((field, target));
            }
        }
        None
    }
}

pub struct CmsConfigMember {
    pub field: CmsConfigField,
    pub path: String,
    pub live_source: Option<Arc<str>>,
    pub target: Option<TextRange>,
    pub is_source: bool,
}

pub(crate) fn unwrap_nullable(ty: &Type) -> Option<&Type> {
    if ty.kind() == Kind::Object {
        return Some(ty);
    }
    if ty.kind() != Kind::Union {
        return None;
    }
    let mut non_null = ty
        .arguments()
        .iter()
        .filter(|member| member.kind() != Kind::Null);
    let first = non_null.next()?;
    (non_null.next().is_none() && first.kind() == Kind::Object).then_some(first)
}

impl PhpAccessResolver<'_> {
    pub(crate) fn config_for(&self, path: &str) -> Option<Rc<ConfigTypes>> {
        if !self.lenient || !path.contains("cms-element-") {
            return None;
        }
        self.config_for_element(&self.cms_element_name(path)?)
    }

    fn config_for_element(&self, element: &str) -> Option<Rc<ConfigTypes>> {
        let cache = &self.cross.configs;
        if let Some(config) = cache.borrow().get(element) {
            return config.clone();
        }
        let config = self.twig?.cms_config(element).map(|config| {
            Rc::new(ConfigTypes::new(
                config,
                !self.snapshot().classes(FIELD).is_empty(),
            ))
        });
        cache
            .borrow_mut()
            .insert(element.to_owned(), config.clone());
        config
    }

    pub(crate) fn cms_config_member_type(
        &self,
        path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
        receiver: &Type,
        name: &str,
    ) -> Option<Type> {
        if !self.lenient {
            return None;
        }
        let cache = &self.cross.configs;
        let single = unwrap_nullable(receiver);
        match name {
            "elements" if single.is_some_and(|ty| ty.name() == COLLECTION) => {
                let single = single?;
                cache
                    .borrow()
                    .values()
                    .flatten()
                    .find(|config| config.collection.ptr_eq(single))
                    .map(|config| config.elements.clone())
            }
            "value" if single.is_some_and(|ty| ty.name() == FIELD) => {
                let single = single?;
                cache
                    .borrow()
                    .values()
                    .flatten()
                    .find_map(|config| config.entry(single, name).map(|(field, _)| field.kind.ty()))
            }
            "config" | "translated" | "fieldConfig" => {
                let element = self.slot_element_name(path, root, accessor, receiver)?;
                let config = self.config_for_element(&element)?;
                Some(match name {
                    "config" => config.raw.clone(),
                    "fieldConfig" => config.collection.clone(),
                    _ => {
                        let mut fields = self
                            .translated_shape(receiver)
                            .map(|ty| ty.fields().to_vec())
                            .unwrap_or_default();
                        fields.retain(|f| &*f.name != "config");
                        fields.push(ShapeField::new("config", config.raw.clone()));
                        Type::array_shape(fields, true)
                    }
                })
            }
            _ => None,
        }
    }

    pub(crate) fn config_map_item(&self, ty: &Type) -> Option<Type> {
        if !self.lenient {
            return None;
        }
        // A dynamic key (including a loop over the settings) has no single
        // declaration, even when all defaults happen to have the same type.
        self.cross
            .configs
            .borrow()
            .values()
            .flatten()
            .find_map(|config| {
                if config.raw.ptr_eq(ty) {
                    Some(raw_entry(Type::mixed()))
                } else if config.elements.ptr_eq(ty) {
                    Some(Type::named(FIELD, vec![]))
                } else {
                    None
                }
            })
    }

    /// Highlighting only needs the origin, without copying paths or defaults.
    pub fn is_cms_config_member(&self, receiver: &Type, name: &str) -> bool {
        self.with_config_member(receiver, name, |_, _, _, _| ())
            .is_some()
    }

    pub fn cms_config_member(&self, receiver: &Type, name: &str) -> Option<CmsConfigMember> {
        self.with_config_member(receiver, name, |config, field, target, is_source| {
            CmsConfigMember {
                field: field.clone(),
                path: config.path.clone(),
                live_source: config.live_source.clone(),
                target,
                is_source,
            }
        })
    }

    fn with_config_member<T>(
        &self,
        receiver: &Type,
        name: &str,
        project: impl FnOnce(&CmsConfig, &CmsConfigField, Option<TextRange>, bool) -> T,
    ) -> Option<T> {
        if !self.lenient {
            return None;
        }
        let configs = self.cross.configs.borrow();
        if configs.is_empty() {
            return None;
        }
        // A guarded fallback can coexist with a hash from an explicit
        // include. Keep the registration when it is the only known one.
        let receivers = if receiver.kind() == Kind::Union {
            receiver.arguments()
        } else {
            std::slice::from_ref(receiver)
        };
        let mut matches = receivers.iter().flat_map(|ty| {
            configs.values().flatten().filter_map(move |config| {
                let (field, target) = config.entry(ty, name)?;
                Some((config, ty, field, target))
            })
        });
        let (config, ty, field, target) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        Some(project(
            &config.config,
            field,
            target,
            name == "source" && !config.is_map(ty),
        ))
    }
}
