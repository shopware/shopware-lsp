//! Input shapes accepted by the standard DAL field serializers. Keep
//! this separate from the type of the hydrated entity property.
mod extract;
mod options;
pub use options::{WriteChoice, WriteOptions};

use crate::index::short_name;
use crate::{Definition, Field};
pub(crate) use extract::{CreateDefaults, FieldFlags};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteType {
    Boolean,
    Integer,
    Numeric,
    String,
    ToOne,
    ToMany,
}

impl WriteType {
    /// What the serializer accepts, as part of a message.
    pub fn expected(self) -> &'static str {
        match self {
            Self::ToMany => "a collection of associated rows",
            Self::ToOne => "a single associated row",
            Self::Boolean => "a boolean",
            Self::Integer => "an integer",
            Self::Numeric => "a number or numeric string",
            Self::String => "a string",
        }
    }
}

/// FloatField uses PHP's is_numeric. Exclude spellings such as NaN and Inf
/// accepted by Rust's float parser.
pub fn is_numeric_string(value: &str) -> bool {
    value.bytes().any(|byte| byte.is_ascii_digit()) && value.trim_ascii().parse::<f64>().is_ok()
}

impl Field {
    /// Recognise only known serializers, including equivalent app XML types.
    /// Translated fields, custom serializers and free-form data stay opaque.
    pub fn write_type(&self) -> Option<WriteType> {
        if self.runtime || self.computed {
            return None;
        }
        if self.is_to_many() {
            return Some(WriteType::ToMany);
        }
        Some(match self.type_.as_str() {
            "BoolField" | "bool" => WriteType::Boolean,
            "IntField" | "int" => WriteType::Integer,
            "FloatField" | "float" => WriteType::Numeric,
            "StringField" | "LongTextField" | "string" | "text" => WriteType::String,
            "ManyToOneAssociationField"
            | "OneToOneAssociationField"
            | "ParentAssociationField"
            | "ManyToOne"
            | "OneToOne"
                if self.association =>
            {
                WriteType::ToOne
            }
            _ => return None,
        })
    }
}

/// A required input after accounting for defaults and child inheritance.
/// A field with both defaults is indistinguishable from an optional input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CreateRequirement {
    #[default]
    Optional,
    Required,
    ParentOnly,
    ChildOnly,
}

impl CreateRequirement {
    pub fn applies(self, child: bool) -> bool {
        match self {
            Self::Optional => false,
            Self::Required => true,
            Self::ParentOnly => !child,
            Self::ChildOnly => child,
        }
    }
}

impl Definition {
    /// IdFieldSerializer generates an ID if this property is unset. For
    /// other identities an upsert might refer to an existing record.
    pub fn generated_create_key(&self) -> Option<&str> {
        if self.kind != "entity" {
            return None;
        }
        let mut keys = self.fields.iter().filter(|field| {
            field.primary
                && !matches!(
                    field.type_.as_str(),
                    "VersionField" | "ReferenceVersionField"
                )
        });
        let key = keys.next()?;
        (key.type_ == "IdField" && keys.next().is_none()).then_some(&key.name)
    }

    /// FkFieldSerializer fills an absent foreign key with the ID of that
    /// entity in the write context: the language of the request, the row
    /// itself, or a record written through another association of the row.
    fn context_supplies(&self, key: &Field, supplied: &impl Fn(&str) -> bool) -> bool {
        let target = key.target_class.as_str();
        !target.is_empty()
            && (short_name(target) == "LanguageDefinition"
                || target == self.fully_qualified_class
                || self.fields.iter().any(|other| {
                    other.target_class == target
                        && other.write_type() == Some(WriteType::ToOne)
                        && supplied(&other.name)
                }))
    }

    /// Required input properties for a known create. An owning association
    /// can populate its FK, and translations can be written inline or under
    /// the translations key. Never require a whole association by name.
    pub fn missing_create_fields<'a>(
        &'a self,
        child: bool,
        supplied: impl Fn(&str) -> bool,
        association: impl Fn(&Field) -> Option<&'a Definition>,
    ) -> Vec<&'a str> {
        let mut missing = Vec::new();
        for field in &self.fields {
            if !field.create.applies(child)
                || supplied(&field.name)
                || (!field.source_file.is_empty() && supplied("extensions"))
            {
                continue;
            }
            match field.type_.as_str() {
                "TranslationsAssociationField" => {
                    if let Some(target) = association(field) {
                        for translated in &target.fields {
                            if translated.create.applies(false)
                                && self.fields.iter().any(|f| {
                                    f.type_ == "TranslatedField" && f.name == translated.name
                                })
                                && !supplied(&translated.name)
                            {
                                missing.push(translated.name.as_str());
                            }
                        }
                    }
                    continue;
                }
                "TranslatedField" if supplied("translations") => continue,
                "FkField" if self.context_supplies(field, &supplied) => continue,
                "FkField"
                    if !field.storage_name.is_empty()
                        && self.fields.iter().any(|other| {
                            other.storage_name == field.storage_name
                                && other.write_type() == Some(WriteType::ToOne)
                                && supplied(&other.name)
                        }) =>
                {
                    continue;
                }
                _ => {}
            }
            missing.push(field.name.as_str());
        }
        missing.sort_unstable();
        missing.dedup();
        missing
    }
}
