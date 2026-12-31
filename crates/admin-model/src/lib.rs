//! Pure Shopware Administration data models, CST parsers, Vue/JS/Twig
//! extraction, and static scope/type-expression helpers.
//!
//! Stateless over syntax trees — no SQLite store or [`swlsp_admin::AdminComponentIndexer`].
#![allow(clippy::too_many_arguments)]

#[allow(unused_imports)]
pub(crate) use serde::{Deserialize, Serialize};
#[allow(unused_imports)]
pub(crate) use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
#[allow(unused_imports)]
pub(crate) use swlsp_parser_js::{query as jsquery, syntax as jssyntax};
#[allow(unused_imports)]
pub(crate) use swlsp_parser_twig::{ast as twigast, query as twigquery, syntax as twigsyntax};
#[allow(unused_imports)]
pub(crate) use swlsp_syntax::{
    Kind, LineIndex, SyntaxElement, SyntaxNode, SyntaxNodeExt, SyntaxToken, SyntaxTokenExt,
    TextRange, TextSize,
};
#[allow(unused_imports)]
pub(crate) use swlsp_uriutil::filepath;

/// Declares an enumeration that is stored and displayed as a string. The
/// `#[default]` `Unset` variant stands for an absent value and renders as `""`.
macro_rules! string_enum {
    ($(#[$meta:meta])* $vis:vis enum $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
        $vis enum $name {
            #[default]
            Unset,
            $($variant),+
        }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self {
                    Self::Unset => "",
                    $(Self::$variant => $text),+
                }
            }

            /// Parses the string form; unknown values are `None`.
            #[allow(dead_code)]
            pub fn from_text(value: &str) -> Option<Self> {
                match value {
                    "" => Some(Self::Unset),
                    $($text => Some(Self::$variant),)+
                    _ => None,
                }
            }

            pub fn is_unset(self) -> bool {
                self == Self::Unset
            }
        }

        /// Persisted as the string form; unknown strings read back as `Unset`.
        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
                let value = <std::borrow::Cow<'de, str> as serde::Deserialize>::deserialize(deserializer)?;
                Ok(Self::from_text(&value).unwrap_or_default())
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

mod api_request_syntax;
mod application_container_syntax;
mod attrs_fallthrough;
mod builtin_directives;
mod cms_config_model;
mod component;
mod definition_parser_component;
mod definition_parser_events;
mod definition_parser_members;
mod definition_parser_props;
mod definition_parser_registration;
mod definition_parser_setup;
mod dynamic_component;
mod dynamic_component_helpers;
mod feature_branch;
mod indexer_javascript;
mod javascript_analysis;
mod local_values;
mod mapped_store_members;
mod meteor_declaration;
mod native_block;
mod object_binding;
mod passed_props;
mod patterns;
mod privilege;
mod runtime_context;
pub mod runtime_registry;
mod script_setup;
mod script_setup_helpers;
mod service_shapes;
mod shopware_utils_index;
mod shopware_utils_syntax;
mod slot_parser;
mod slot_scope_syntax;
mod static_member;
mod template_refs;
mod twig_reference;
mod twig_vue_helpers;
mod type_syntax;
mod usage_collector;
mod usage_javascript;
mod usage_symbol_javascript;
mod usage_symbol_registration;
mod usage_symbol_twig;
mod usage_symbol_twig_base;
mod usage_twig;
mod usage_twig_helpers;
mod usage_types;
mod value_type;
mod vue_expression_helpers;
mod vue_scope_bindings;
mod vue_scope_calls;
mod vue_scope_inference;
mod vue_scope_members;
mod vue_scope_types;

pub use api_request_syntax::*;
#[allow(unused_imports)]
pub use application_container_syntax::*;
#[allow(unused_imports)]
pub use attrs_fallthrough::*;
pub use builtin_directives::*;
#[allow(unused_imports)]
pub use cms_config_model::*;
#[allow(unused_imports)]
pub use component::*;
#[allow(unused_imports)]
pub use definition_parser_component::*;
#[allow(unused_imports)]
pub use definition_parser_events::*;
#[allow(unused_imports)]
pub use definition_parser_members::*;
#[allow(unused_imports)]
pub use definition_parser_props::*;
#[allow(unused_imports)]
pub use definition_parser_registration::*;
#[allow(unused_imports)]
pub use definition_parser_setup::*;
#[allow(unused_imports)]
pub use dynamic_component::*;
#[allow(unused_imports)]
pub use dynamic_component_helpers::*;
#[allow(unused_imports)]
pub use indexer_javascript::*;
#[allow(unused_imports)]
pub use javascript_analysis::*;
pub use mapped_store_members::*;
#[allow(unused_imports)]
pub use meteor_declaration::*;
#[allow(unused_imports)]
pub use native_block::*;
pub use passed_props::*;

#[allow(unused_imports)]
pub use local_values::*;
pub use object_binding::*;
#[allow(unused_imports)]
pub use patterns::*;
#[allow(unused_imports)]
pub use privilege::*;
#[allow(unused_imports)]
pub use runtime_context::*;
#[allow(unused_imports)]
pub use runtime_registry::*;
#[allow(unused_imports)]
pub use script_setup::*;
#[allow(unused_imports)]
pub use script_setup_helpers::*;
pub use service_shapes::*;
#[allow(unused_imports)]
pub use shopware_utils_index::*;
pub use shopware_utils_syntax::*;
#[allow(unused_imports)]
pub use slot_parser::*;
#[allow(unused_imports)]
pub use slot_scope_syntax::*;
#[allow(unused_imports)]
pub use static_member::*;
#[allow(unused_imports)]
pub(crate) use swlsp_parser_twig::query::block_deprecation;
#[allow(unused_imports)]
pub use template_refs::*;
#[allow(unused_imports)]
pub use twig_reference::*;
#[allow(unused_imports)]
pub use twig_vue_helpers::*;
#[allow(unused_imports)]
pub use type_syntax::*;
#[allow(unused_imports)]
pub use usage_collector::*;
#[allow(unused_imports)]
pub use usage_javascript::*;
#[allow(unused_imports)]
pub use usage_symbol_javascript::*;
#[allow(unused_imports)]
pub use usage_symbol_registration::*;
#[allow(unused_imports)]
pub use usage_symbol_twig::*;
#[allow(unused_imports)]
pub use usage_symbol_twig_base::*;
#[allow(unused_imports)]
pub use usage_twig::*;
#[allow(unused_imports)]
pub use usage_twig_helpers::*;
#[allow(unused_imports)]
pub use usage_types::*;
#[allow(unused_imports)]
pub use value_type::*;
#[allow(unused_imports)]
pub use vue_expression_helpers::*;
#[allow(unused_imports)]
pub use vue_scope_bindings::*;
#[allow(unused_imports)]
pub use vue_scope_calls::*;
#[allow(unused_imports)]
pub use vue_scope_inference::*;
#[allow(unused_imports)]
pub use vue_scope_members::*;
#[allow(unused_imports)]
pub use vue_scope_types::*;
