//! Twig template domain: template files, blocks, inheritance, references,
//! macros, globals and extension callables.

mod app_script;
pub use app_script::{
    InvalidWriterInput, ScriptContext, ScriptServiceAccess, ScriptServiceCall, UnusedResponse,
    WriterInput, WriterPayloads, WriterRow, WriterTarget, is_script_path, script_blocks,
    script_config_key_at, script_route_parameter, script_service_accesses, script_writer_payloads,
};
mod builtins;
mod bundle;
mod cms_block;
pub use cms_block::{CmsBlock, CmsBlockSlot, CmsSlotArgument};
mod cms_config;
pub use cms_config::*;
mod context;
mod document_memo;
mod documentation;
mod dump_type;
mod include_completion;
pub use include_completion::{IncludeCompletion, IncludePosition, include_completion_at};
mod include_call;
pub use include_call::{
    HashArgument, HashArgument as IncludeArgument, IncludeCall, closed_tag, hash_arguments,
    hash_insertion, include_calls,
};
mod includes;
pub use includes::{IncludeSuggestions, computed_includes, include_matches, include_pattern_at};
mod enum_reference;
mod extension_parser;
mod extension_usage;
mod generate_types;
mod global;
pub use generate_types::{InferredInput, types_tag_insertion};
mod guard;
mod indexer;
mod inference;
mod literal_completion;
pub use literal_completion::{
    HashKeyCompletion, HashValueCompletion, HashValueKind, LiteralCompletion, LiteralStep,
    hash_key_completion_at, hash_value_completion_at, hash_value_or_item_at, literal_completion_at,
    literal_hash_entries, nested_literal_hashes,
};
mod literal_value;
pub use literal_value::{
    LiteralProperty, LiteralResolver, LiteralValue, ResolvedLiteral, literal_properties,
};
mod locals;
mod loop_binding;
mod macro_return;
mod macros;
mod missing_block;
pub use missing_block::BlockLinks;
mod narrowing;
mod origin;
pub use origin::{OriginKind, OriginTrace, VariableOrigin};
mod parser;
mod path;
mod php_access;
mod php_call;
mod php_members;
mod php_usage;
mod providers;
pub use providers::{ContainerGlobal, RouteProvider, RouteTarget, ServiceProvider, ServiceTarget};
mod reference;
mod render_block;
mod scope;
mod script_repository;
pub use script_repository::{
    ScriptAggregation, ScriptAggregationLookup, ScriptAggregationOccurrences, ScriptCriteriaUse,
    ScriptCriteriaUses,
};
mod security;
mod struct_extension;
pub use struct_extension::{StructExtensionNames, StructExtensionRead, StructExtensionTarget};
mod see;
mod symfony_types;
mod template_variable;
mod test_expression;
mod token_parser;
mod translated;
pub use translated::{DalProvider, EntityClasses, TranslatedField};
mod types_tag;
mod undefined;
mod versioning_service;

pub use context::{ABSTRACT_TEMPLATE_MARKER, template_file_is_abstract, template_is_abstract};
pub use document_memo::DocumentMemo;
pub use documentation::*;
pub use dump_type::{DUMP_TYPE_TAG, DumpedType, is_identifier as is_twig_identifier};
pub use enum_reference::*;
pub use extension_parser::*;
pub use extension_usage::*;
pub use global::*;
pub use guard::*;
pub use indexer::TwigIndexer;
pub use indexer::php_usages::php_usages_in_document_for_target;
pub use inference::is_nullable;
pub use locals::*;
pub use loop_binding::LoopBinding;
pub use macros::*;
pub use parser::*;
pub use path::{
    VERSION_COMMENT_PREFIX, convert_to_relative_path, format_version_comment,
    is_excluded_twig_path, is_storefront_dist_directory, is_storefront_template,
    is_template_asset_path, is_upstream_template, same_path, script_include_name, template_names,
};
pub use php_access::*;
pub use php_call::*;
pub use php_usage::*;
pub use reference::*;
pub use render_block::*;
pub use security::{AccessRule, access_rules_in_yaml};
pub use see::*;
pub use template_variable::*;
pub use test_expression::*;
pub use token_parser::{TwigTag, TwigTagUsage, parse_twig_token_parsers, twig_tag_usages};
pub use types_tag::*;
pub use undefined::UndefinedVariable;
pub use versioning_service::*;

use std::cmp::Ordering;

/// Case-insensitive ordering with an ASCII fast path.
pub fn compare_fold(left: &str, right: &str) -> Ordering {
    if left.is_ascii() && right.is_ascii() {
        let l = left.bytes().map(|b| b.to_ascii_lowercase());
        let r = right.bytes().map(|b| b.to_ascii_lowercase());
        return l.cmp(r);
    }
    swlsp_textutil::lowercase(left).cmp(&swlsp_textutil::lowercase(right))
}

#[cfg(test)]
mod tests;
