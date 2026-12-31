//! Symfony bundle configuration (`getConfigTreeBuilder()`): the roots and
//! their options, and the root keys, options and `imports` resources used in
//! config files.

mod describe;
mod expression;
mod index;
mod navigation;
mod option;
mod options;
mod parser;
mod reference;
mod tree;
mod yaml;

pub use describe::option_markdown;
pub use index::{Index, Record};
pub use navigation::resource_files;
pub use option::{ANY_KEY, ConfigOption, Deprecation, NodeKind, OptionDefault, OptionValue};
pub use options::{DeclaredOption, Options, same_key};
pub use parser::{Root, roots_in_php};
pub use reference::{ResourceReference, RootReference, resource_reference_at, root_reference_at};
pub use yaml::{Cursor, KeyPath, Position, cursor_at, is_config_file, option_key_at};

#[cfg(test)]
mod tests;
