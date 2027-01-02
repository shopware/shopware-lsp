//! Symfony bundle configuration (`getConfigTreeBuilder()`): the roots and
//! their options, and the root keys, options and `imports` resources used in
//! config files.

mod bundle;
mod cursor;
mod describe;
mod entries;
mod expression;
mod index;
mod navigation;
mod option;
mod options;
mod parser;
mod php_config;
mod reference;
mod tree;
mod yaml;

pub use cursor::{Cursor, KeyPath, Position};
pub use describe::option_markdown;
pub use entries::{
    Entry, Section, cursor_at, entries, is_config_file, may_set_options, option_key_at, sections,
};
pub use index::{Index, Record};
pub use navigation::resource_files;
pub use option::{ANY_KEY, ConfigOption, Deprecation, NodeKind, OptionDefault, OptionValue};
pub use options::{DeclaredOption, Options, same_key};
pub use parser::{Definition, Root, roots_in_php};
pub use php_config::php_literal;
pub use reference::{ResourceReference, RootReference, resource_reference_at, root_reference_at};

#[cfg(test)]
mod tests;
