//! Shopware DAL, App Script and snippet file analyzers.

mod admin_dataset;
mod app_script;
mod app_script_criteria;
mod app_script_writer;
mod dal_definition;
mod dal_entity;
mod dal_field;
mod dal_write;
mod json_keys;
mod primary_order;
mod snippet_collision;
mod snippet_files;
mod theme_texts;
mod util;

#[cfg(test)]
mod tests;

pub(crate) use admin_dataset::{
    AdminDataset, MISSING as DATASET_MISSING, UNFILTERED as DATASET_UNFILTERED,
};
pub use app_script::AppScriptAnalyzer;
pub(crate) use app_script_criteria::AppScriptCriteria;
pub(crate) use app_script_writer::AppScriptWriter;
pub use dal_definition::DalDefinitionAnalyzer;
pub use dal_entity::DalEntityAnalyzer;
pub(crate) use dal_field::DalFieldAnalyzer;
pub(crate) use dal_write::DalWriteAnalyzer;
pub(crate) use json_keys::{pair_key, pair_value, pairs, root_object};
pub(crate) use primary_order::PrimaryOrderAnalyzer;
pub(crate) use snippet_collision::CoreSnippets;
pub use snippet_files::SnippetFileAnalyzer;
pub(crate) use snippet_files::{
    MISSING_CODE as SNIPPET_FILE_MISSING_CODE, is_snippet_file, main_snippet_file,
    translated_snippet_files,
};
pub(crate) use theme_texts::{DEPRECATED_CODE as THEME_TEXT_DEPRECATED_CODE, ThemeTextAnalyzer};
