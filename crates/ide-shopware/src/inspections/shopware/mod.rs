//! Shopware DAL, App Script and snippet inspections with quick fixes.

mod admin_dataset;
mod app_permission;
mod app_script;
mod app_script_writer;
mod choice;
mod dal_write;
pub(crate) mod snippet_files;
mod theme_texts;

#[cfg(test)]
mod tests;

pub(crate) use admin_dataset::new_admin_dataset;
pub use app_permission::ADD_APP_READ_PERMISSION_FIX_ID;
pub use app_script::new_app_script;
pub(crate) use app_script_writer::{ADD_REQUIRED_FIELDS, new_app_script_writer};
pub(crate) use choice::{
    CHANGE_FILTER_CHOICE, CHANGE_WRITER_CHOICE, ChoiceCorrection, filter_inspection,
};
pub(crate) use dal_write::{ADD_ENTITY_FIELDS, new_dal_write};
pub use snippet_files::{ADD_MISSING_SNIPPETS_FIX_ID, new_snippet_files};
pub use theme_texts::{MOVE_THEME_TEXTS_FIX_ID, new_theme_texts};
