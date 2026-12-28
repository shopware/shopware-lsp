//! Storefront theme configuration (`theme.json`) and icon packs.

mod edit;
mod icon_provider;
mod indexer;
mod json;
mod parser;
mod texts;
mod types;

pub use edit::{NewThemeField, add_theme_field};
pub use icon_provider::{ExtensionPaths, IconProvider};
pub use indexer::{ThemeConfigIndexer, is_theme_file};
pub use parser::{
    ThemeConfigError, parse_theme_config, parse_theme_config_tree, scss_field_at, style_aliases,
};
pub use texts::{Snippets, ThemePlaces, ThemeTexts, config_inheritance, theme_texts};
pub use types::ThemeConfigField;
