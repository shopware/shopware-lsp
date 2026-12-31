//! Shopware Administration intelligence.
//!
//! Pure data models and CST parsers live in `swlsp-admin-model` and are
//! re-exported here so callers keep one flat namespace. This crate adds
//! [`AdminComponentIndexer`], [`ApiRequestIndex`], persistence in the shared
//! workspace store, and cross-file component/type/slot resolution.
#![allow(clippy::too_many_arguments)]

// Shared crate-internal prelude: every module starts with `use crate::*;`,
// which brings these into scope next to the flat crate namespace.
#[allow(unused_imports)]
pub(crate) use serde::{Deserialize, Serialize};
#[allow(unused_imports)]
pub(crate) use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
#[allow(unused_imports)]
pub(crate) use swlsp_parser_js::{query as jsquery, syntax as jssyntax};
#[allow(unused_imports)]
pub(crate) use swlsp_parser_twig::{ast as twigast, query as twigquery, syntax as twigsyntax};
#[allow(unused_imports)]
pub(crate) use swlsp_store::{DataIndexer, Mutation, ParsedFile, Result as IndexResult};
#[allow(unused_imports)]
pub(crate) use swlsp_syntax::{
    Kind, LineIndex, SyntaxElement, SyntaxNode, SyntaxNodeExt, SyntaxToken, SyntaxTokenExt,
    TextRange, TextSize,
};
#[allow(unused_imports)]
pub(crate) use swlsp_uriutil::filepath;

#[allow(unused_imports)]
pub use swlsp_admin_model::*;

mod api_request;
mod api_responses;
mod application_container;
mod attrs_fallthrough;
mod cms_config;
mod component_type_inference;
mod dynamic_component_resolution;
mod entity_schema;
mod indexer;
mod indexer_catalog;
mod indexer_components;
mod indexer_effective;
mod indexer_super;
mod indexer_twig_vue;
mod indexer_usage;
mod indexer_usage_symbol;
mod javascript_member;
mod live_vue;
mod passed_props;
mod script_setup_contract;
mod shopware_context;
mod shopware_utils;
mod slot_items;
mod slot_scope;
mod template_refs;
mod type_index;
mod type_resolver;
mod workspace_symbols;

#[allow(unused_imports)]
pub use api_request::*;
pub use api_responses::*;
#[allow(unused_imports)]
pub use application_container::*;
#[allow(unused_imports)]
pub use cms_config::*;
#[allow(unused_imports)]
pub use component_type_inference::*;
#[allow(unused_imports)]
pub use dynamic_component_resolution::*;
pub use entity_schema::*;
#[allow(unused_imports)]
pub use indexer::*;
#[allow(unused_imports)]
pub use indexer_catalog::*;
#[allow(unused_imports)]
pub use indexer_components::*;
#[allow(unused_imports)]
pub use indexer_effective::*;
pub use indexer_super::*;
#[allow(unused_imports)]
pub use indexer_twig_vue::*;
#[allow(unused_imports)]
pub use indexer_usage::*;
#[allow(unused_imports)]
pub use indexer_usage_symbol::*;
pub use javascript_member::*;
#[allow(unused_imports)]
pub use live_vue::*;
pub(crate) use passed_props::PASSED_PROP_LEVELS;
#[allow(unused_imports)]
pub use script_setup_contract::*;
#[allow(unused_imports)]
pub use shopware_context::*;
#[allow(unused_imports)]
pub use shopware_utils::*;
#[allow(unused_imports)]
pub use slot_scope::*;
#[allow(unused_imports)]
pub use template_refs::*;
#[allow(unused_imports)]
pub use type_index::*;
#[allow(unused_imports)]
pub use type_resolver::*;
#[allow(unused_imports)]
pub use workspace_symbols::*;

#[cfg(test)]
mod tests;
