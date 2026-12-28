//! Twig, Twig component, snippet and translation analyzers.

mod argument;
mod component;
mod component_prop;
mod deprecation;
mod enums;
mod include;
mod live_event;
mod macros;
mod markup;
mod member;
mod render_block;
mod snippet;
mod template;
mod translation;
mod variable;
mod versioning;

#[cfg(test)]
mod tests;

pub use component::TwigComponentAnalyzer;
pub(crate) use component_prop::ComponentPropAnalyzer;
#[cfg(test)]
pub(crate) use component_prop::PROP_FIX;
pub use deprecation::TwigDeprecationAnalyzer;
pub use enums::TwigEnumAnalyzer;
#[cfg(test)]
pub(crate) use include::INCLUDE_FIX;
pub(crate) use include::IncludeAnalyzer;
pub use live_event::LiveComponentEventAnalyzer;
pub use macros::TwigMacroAnalyzer;
pub use markup::TwigMarkupAnalyzer;
pub use member::{
    TWIG_MEMBER_NULL_CODE, TwigMemberCallAnalyzer, TwigMemberDeprecationAnalyzer,
    TwigMemberMissingAnalyzer, TwigNullAccessAnalyzer,
};
pub use render_block::TwigRenderBlockAnalyzer;
pub(crate) use snippet::ADMIN_SNIPPET_MISSING;
pub use snippet::AdminSnippetAnalyzer;
pub use template::TemplateAnalyzer;
pub use translation::TranslationAnalyzer;
pub(crate) use translation::{
    FRONTEND_SNIPPET_MISSING, MISSING_TRANSLATION_DOMAIN_CODE, MISSING_TRANSLATION_KEY_CODE,
};
pub use variable::{
    TWIG_TYPE_DUMPED_CODE, TWIG_VARIABLE_UNDEFINED_CODE, TwigDumpTypeAnalyzer,
    TwigUndefinedVariableAnalyzer,
};
pub use versioning::{
    TWIG_BLOCK_DEPRECATED_CODE, TWIG_BLOCK_MISSING_CODE, TWIG_BLOCK_REDUNDANT_OVERRIDE_CODE,
    TWIG_VERSIONING_COMMENT_MISSING_CODE, TWIG_VERSIONING_ORIGINAL_MISSING_CODE,
    TWIG_VERSIONING_OUTDATED_CODE, TwigVersioningAnalyzer, TwigVersioningPayload,
};

use serde_json::Value;
use swlsp_textutil::{eq_ignore_case, lowercase};
use swlsp_uriutil::filepath;

/// `strings.ToLower(filepath.Ext(path))`.
pub(crate) fn lower_ext(path: &str) -> String {
    lowercase(filepath::ext(path))
}

/// A JSON string list (`[]` when empty).
pub(crate) fn strings_value(values: Vec<String>) -> Value {
    Value::Array(values.into_iter().map(Value::String).collect())
}

pub(crate) fn contains_fold<S: AsRef<str>>(values: &[S], value: &str) -> bool {
    values
        .iter()
        .any(|candidate| eq_ignore_case(candidate.as_ref(), value))
}

/// CamelCase/snake_case to kebab-case.
pub(crate) fn live_argument_attribute_segment(value: &str) -> String {
    let mut result = String::with_capacity(value.len() + 4);
    for (index, character) in value.char_indices() {
        if character.is_ascii_uppercase() {
            if index != 0 {
                result.push('-');
            }
            result.push(character.to_ascii_lowercase());
            continue;
        }
        if character == '_' {
            result.push('-');
            continue;
        }
        result.push(character);
    }
    result.trim_matches('-').to_owned()
}

/// `uriutil.Path` ignoring the error.
pub(crate) fn uri_path(uri: &str) -> String {
    swlsp_uriutil::path(uri).unwrap_or_default()
}
