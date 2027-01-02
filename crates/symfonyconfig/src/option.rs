//! One option of a bundle configuration.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use swlsp_php::PhpIndex;
use swlsp_php_semantic::SymbolKind;
use swlsp_php_types::Kind;
use swlsp_syntax::TextRange;

/// Any key of a map, or any item of a list.
pub const ANY_KEY: &str = "*";

/// An option declared in `getConfigTreeBuilder()` or `configure()`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigOption {
    /// The keys from the root to the option, with [`ANY_KEY`] for the
    /// entries of a map or list.
    pub path: Vec<String>,
    /// Another name config files may use, such as `adapter` for `adapters`.
    pub singular: String,
    pub kind: NodeKind,
    /// The name in the call that declares it.
    #[serde(with = "crate::parser::range_serde")]
    pub range: TextRange,
    pub info: String,
    pub default: Option<OptionDefault>,
    pub values: Vec<OptionValue>,
    pub required: bool,
    pub deprecation: Option<Deprecation>,
    /// Keys accepted below it that are no options, such as those that
    /// `beforeNormalization()` rewrites.
    pub extra_keys: Vec<String>,
    /// Whether it may accept more keys than the ones that were found.
    pub open: bool,
    /// The file that declares it when that is not the one of its root.
    #[serde(skip)]
    pub file: Option<Arc<str>>,
}

impl ConfigOption {
    /// The last key, [`ANY_KEY`] for the entry of a map or list.
    pub fn name(&self) -> &str {
        self.path.last().map_or("", String::as_str)
    }

    /// The values to choose from as YAML, `null` included. Constants and enums
    /// are looked up in `php`; the unknown ones are left out.
    pub fn yaml_values(&self, php: Option<&PhpIndex>) -> Vec<String> {
        if self.kind == NodeKind::Boolean {
            return vec!["true".to_owned(), "false".to_owned()];
        }
        let mut result: Vec<String> = Vec::new();
        for value in &self.values {
            let resolved = match value {
                OptionValue::Yaml(value) => vec![value.clone()],
                OptionValue::Constant { class, name } => php
                    .and_then(|php| php.find_constants(class, name).into_iter().next())
                    .and_then(|symbol| {
                        let ty = symbol.enum_backing().unwrap_or(&symbol.ty);
                        literal(ty.kind(), ty.name())
                    })
                    .into_iter()
                    .collect(),
                OptionValue::Enum(class) => php
                    .map(|php| php.constants(class))
                    .unwrap_or_default()
                    .iter()
                    .filter(|symbol| symbol.kind == SymbolKind::EnumCase)
                    .filter_map(|symbol| symbol.enum_backing())
                    .filter_map(|ty| literal(ty.kind(), ty.name()))
                    .collect(),
            };
            for value in resolved {
                if !result.contains(&value) {
                    result.push(value);
                }
            }
        }
        result
    }
}

fn literal(kind: Kind, value: &str) -> Option<String> {
    match kind {
        Kind::LiteralString => Some(yaml_string(value)),
        Kind::LiteralInt | Kind::LiteralFloat | Kind::True | Kind::False | Kind::Null => {
            Some(value.to_owned())
        }
        _ => None,
    }
}

/// `value` as a YAML scalar that reads back as a string.
pub(crate) fn yaml_string(value: &str) -> String {
    let plain = value
        .starts_with(|first: char| first.is_ascii_alphanumeric() || matches!(first, '_' | '/'))
        && !value.contains(": ")
        && !value.contains(" #")
        && !value.contains(['\n', '\t', ',', '[', ']', '{', '}'])
        && !value.ends_with([' ', ':'])
        && !swlsp_parser_yaml::query::is_yaml_float(value)
        && !value.starts_with("0x")
        && !["true", "false", "null", "yes", "no", "on", "off", "y", "n"]
            .iter()
            .any(|word| value.eq_ignore_ascii_case(word));
    if plain {
        value.to_owned()
    } else {
        format!("'{}'", value.replace('\'', "''"))
    }
}

/// The type of an option.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeKind {
    /// A map or a list.
    #[default]
    Array,
    Scalar,
    Boolean,
    Integer,
    Float,
    String,
    Enum,
    Variable,
    /// A node type registered by the bundle.
    Other(String),
}

impl NodeKind {
    pub(crate) fn from_name(name: &str) -> Self {
        match name {
            "array" => Self::Array,
            "scalar" => Self::Scalar,
            "boolean" => Self::Boolean,
            "integer" => Self::Integer,
            "float" => Self::Float,
            "string" => Self::String,
            "enum" => Self::Enum,
            "variable" => Self::Variable,
            other => Self::Other(other.to_owned()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Array => "array",
            Self::Scalar => "scalar",
            Self::Boolean => "boolean",
            Self::Integer => "integer",
            Self::Float => "float",
            Self::String => "string",
            Self::Enum => "enum",
            // Anything goes.
            Self::Variable => "mixed",
            Self::Other(name) => name,
        }
    }
}

/// The default of an option.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OptionDefault {
    /// A literal, written as YAML.
    Yaml(String),
    /// The PHP expression that computes it.
    Php(String),
}

impl OptionDefault {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Yaml(text) | Self::Php(text) => text,
        }
    }
}

/// A value an enum option accepts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OptionValue {
    /// A literal, written as YAML.
    Yaml(String),
    Constant {
        class: String,
        name: String,
    },
    /// The values of all cases of a backed enum.
    Enum(String),
}

/// A `->setDeprecated()` call.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Deprecation {
    /// The Composer package and version the deprecation names.
    pub package: String,
    pub version: String,
    /// The message with its placeholders filled in.
    pub message: String,
    /// The option of the same type beside it that the message says to use.
    pub replacement: Option<String>,
}

impl Deprecation {
    pub(crate) fn fill_placeholders(&mut self, path: &[String]) {
        if let Some((name, parent)) = path.split_last() {
            self.message = self
                .message
                .replace("%node%", name)
                .replace("%path%", &parent.join("."));
        }
    }

    /// The message with the release it belongs to. Shopware names the version
    /// that removes the option in its messages, other bundles the one that
    /// deprecated it.
    pub fn text(&self) -> String {
        if self.package.is_empty() || self.package.starts_with("shopware/") {
            return self.message.clone();
        }
        format!("Since {} {}: {}", self.package, self.version, self.message)
    }
}
