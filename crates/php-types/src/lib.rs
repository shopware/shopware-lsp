//! Immutable semantic PHP type algebra.
//!
//! The crate deliberately has no dependency on the PHP index or CST. Syntax
//! frontends produce unresolved type expressions, binders resolve names, and
//! workspace services provide hierarchy information to [`Relations`].
//!
//! # Representation
//!
//! [`Type`] is a single tagged machine word (`Option<Type>` is one word too):
//!
//! - Payload-free builtins (`int`, `mixed`, bare `object`, bare
//!   `self`/`static`/`parent`, …), the canonical defaults
//!   (`array<mixed,mixed>`, `list<mixed>`, `iterable<mixed,mixed>`,
//!   `callable`, `class-string<object>`), and the literals `""`, `0`, `1` are
//!   encoded inline. They never allocate, and cloning/dropping them never
//!   touches a shared reference count, so hot builtins cause no cache-line
//!   contention between indexing threads.
//! - Every other type points at an `Arc`-owned immutable node. Cloning is one
//!   atomic increment. A node stores its kind, one string slot (the semantic
//!   name of named/literal kinds or the eagerly cached canonical text of
//!   composites), its generic/composite
//!   arguments as an exact-length boxed slice, and an optional boxed details
//!   record used only by callables and shapes.
//!
//! Equality and hashing are structural. Canonical text is cached on composite
//! nodes at construction, so [`Type::text`]/[`Type::key`] are free for them.
//!
//! # Names and interning
//!
//! Names are [`Name`] ([`Str`], 16 bytes): `'static` literals, `Arc<str>` for
//! transient analysis, or pointers into the shared [`atom`] arena for published
//! workspace graphs. Constructors do not intern: interning on every
//! construction would add a global lock to inference hot paths. Instead,
//! persistent snapshots run types through a [`Detacher`] or
//! [`Type::canonicalize_node_with`], which interns every name through an
//! [`Interner`] (or the shared [`atom`] generation) and shares structurally
//! identical nodes.
//!
//! # Unicode
//!
//! Quoted literals that decode to invalid UTF-8 (through `\x` or octal
//! escapes) have those bytes replaced with U+FFFD. Printable-character
//! classification uses the `unicode-general-category` tables; case-insensitive
//! names use the one-character case mapping of `swlsp-textutil`.

pub mod atom;
mod kind;
mod parser;
mod quote;
mod relations;
mod render;
mod str;
mod transform;
mod ty;

#[cfg(test)]
mod tests;

pub use kind::Kind;
pub use parser::{ParseError, must_parse, parse, parse_native};
pub use quote::{quote_literal, unquote_literal};
pub use relations::{Hierarchy, Joiner, Relations, Variance};
pub use str::Str;
pub use transform::{
    Detacher, Interner, NameSet, PersistedError, TemplateMap, parse_persisted, phpdoc_alias,
    phpdoc_alias_parts, restore_templates, substitute,
};
pub use ty::{CallableParameter, Name, ShapeField, Type, contains_template, contains_uncertain};
