//! Built-in language registry: maps language ids and file extensions to
//! parsers.
//!
//! Each `swlsp-parser-<language>` crate registers its parser entrypoints via
//! [`ParserSpec`] using `swlsp_syntax::inventory::submit!`, so crates that only
//! need [`LanguageId`] or a subset of languages do not depend on every parser.

use std::sync::{Arc, OnceLock};

use swlsp_syntax::Parse;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LanguageId {
    JavaScript,
    Json,
    Php,
    Scss,
    Twig,
    Vue,
    Xml,
    Yaml,
}

/// Parser entrypoints registered by a `swlsp-parser-<language>` crate.
pub struct ParserSpec {
    pub language: LanguageId,
    pub parse: fn(&str) -> Parse,
    pub parse_shared: fn(Arc<str>) -> Parse,
}

swlsp_syntax::inventory::collect!(ParserSpec);

/// Maps a host language's embedded-section syntax kind (for example Vue's
/// `<template>`, `<script>`, and `<style>` blocks) to the embedded language.
pub struct EmbeddedSectionSpec {
    pub host: LanguageId,
    pub node_kind: swlsp_syntax::Kind,
    pub embedded: LanguageId,
}

swlsp_syntax::inventory::collect!(EmbeddedSectionSpec);

static PARSERS: OnceLock<[Option<&'static ParserSpec>; 8]> = OnceLock::new();
static EMBEDDED_SECTIONS: OnceLock<Vec<&'static EmbeddedSectionSpec>> = OnceLock::new();

fn parsers() -> &'static [Option<&'static ParserSpec>; 8] {
    PARSERS.get_or_init(|| {
        let mut table = [None; 8];
        for spec in swlsp_syntax::inventory::iter::<ParserSpec> {
            let slot = &mut table[spec.language.index()];
            assert!(
                slot.is_none(),
                "duplicate parser registration for {:?}",
                spec.language
            );
            *slot = Some(spec);
        }
        table
    })
}

fn embedded_sections() -> &'static [&'static EmbeddedSectionSpec] {
    EMBEDDED_SECTIONS.get_or_init(|| {
        swlsp_syntax::inventory::iter::<EmbeddedSectionSpec>
            .into_iter()
            .collect()
    })
}

impl LanguageId {
    pub const ALL: [LanguageId; 8] = [
        LanguageId::JavaScript,
        LanguageId::Json,
        LanguageId::Php,
        LanguageId::Scss,
        LanguageId::Twig,
        LanguageId::Vue,
        LanguageId::Xml,
        LanguageId::Yaml,
    ];

    const fn index(self) -> usize {
        match self {
            LanguageId::JavaScript => 0,
            LanguageId::Json => 1,
            LanguageId::Php => 2,
            LanguageId::Scss => 3,
            LanguageId::Twig => 4,
            LanguageId::Vue => 5,
            LanguageId::Xml => 6,
            LanguageId::Yaml => 7,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            LanguageId::JavaScript => "javascript",
            LanguageId::Json => "json",
            LanguageId::Php => "php",
            LanguageId::Scss => "scss",
            LanguageId::Twig => "twig",
            LanguageId::Vue => "vue",
            LanguageId::Xml => "xml",
            LanguageId::Yaml => "yaml",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|language| language.as_str() == id)
    }

    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            LanguageId::JavaScript => &["js", "ts"],
            LanguageId::Json => &["json"],
            LanguageId::Php => &["php"],
            LanguageId::Scss => &["scss"],
            LanguageId::Twig => &["twig", "html"],
            LanguageId::Vue => &["vue"],
            LanguageId::Xml => &["xml", "xlf", "xliff"],
            LanguageId::Yaml => &["yaml", "yml"],
        }
    }

    /// Language for a path by its (case-insensitive) extension.
    pub fn from_path(path: &str) -> Option<Self> {
        let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|language| language.extensions().contains(&extension.as_str()))
    }

    /// Parses `source` with the language's native lossless parser.
    pub fn parse(self, source: &str) -> Option<Parse> {
        parsers()[self.index()].map(|spec| (spec.parse)(source))
    }

    /// Like [`LanguageId::parse`], but the tree shares `source` instead of
    /// copying it, so callers that already hold the text in an `Arc<str>`
    /// keep a single copy.
    pub fn parse_shared(self, source: Arc<str>) -> Option<Parse> {
        parsers()[self.index()].map(|spec| (spec.parse_shared)(source))
    }

    /// Returns the embedded language associated with `node_kind` when inside
    /// a host document of language `self` (for example Vue SFC sections).
    pub fn embedded_language(self, node_kind: swlsp_syntax::Kind) -> Option<LanguageId> {
        embedded_sections()
            .iter()
            .find(|spec| spec.host == self && spec.node_kind == node_kind)
            .map(|spec| spec.embedded)
    }
}
