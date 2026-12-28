//! Mixin lookup shared by the SCSS providers and inspections: the indexed
//! definitions and includes, with those of the open document taken from its
//! live tree.

use swlsp_lsp_protocol as protocol;
use swlsp_store::Result;
use swlsp_style::{
    ByteRange, Index, MixinAnalysis, MixinDefinition, MixinInclude, MixinUsage, SourcePosition,
    analyze_mixins, is_module_file, module_namespaces, normalize_variable_name, shares_style_area,
};
use swlsp_syntax::{LineIndex, SyntaxNode};
use swlsp_uriutil::filepath;

/// Which stylesheet an include takes its mixin from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MixinSource {
    /// No namespace: any imported stylesheet.
    Global,
    /// The module behind a `@use` namespace.
    Module(String),
    /// A namespace no `@use` of the document declares.
    UnknownModule,
    /// A module of Sass itself (`meta.load-css`).
    BuiltIn,
}

/// The mixins of one open document and the workspace behind it.
pub(crate) struct DocumentMixins<'a> {
    index: &'a Index,
    path: &'a str,
    pub analysis: MixinAnalysis,
    namespaces: Vec<(Option<String>, String)>,
}

impl<'a> DocumentMixins<'a> {
    pub fn new(index: &'a Index, path: &'a str, root: &SyntaxNode) -> Self {
        Self {
            index,
            path,
            analysis: analyze_mixins(path, root),
            namespaces: module_namespaces(root),
        }
    }

    /// Whether `file` is the open document, whose live tree wins over its
    /// index entry. An indexed path may use other separators on Windows.
    fn is_open(&self, file: &str) -> bool {
        file == self.path || filepath::clean(file) == filepath::clean(self.path)
    }

    pub fn include_at(&self, offset: u32) -> Option<&MixinInclude> {
        self.analysis
            .includes
            .iter()
            .find(|include| touches(include.usage.range, offset))
    }

    pub fn definition_at(&self, offset: u32) -> Option<&MixinDefinition> {
        self.analysis
            .definitions
            .iter()
            .find(|definition| touches(definition.range, offset))
    }

    pub fn source(&self, include: &MixinInclude) -> MixinSource {
        self.namespace_source(include.namespace.as_deref())
    }

    fn namespace_source(&self, namespace: Option<&str>) -> MixinSource {
        let Some(namespace) = namespace else {
            return MixinSource::Global;
        };
        match self
            .namespaces
            .iter()
            .find(|(name, _)| name.as_deref() == Some(namespace))
        {
            Some((_, url)) if url.starts_with("sass:") => MixinSource::BuiltIn,
            Some((_, url)) => MixinSource::Module(url.clone()),
            None => MixinSource::UnknownModule,
        }
    }

    /// Whether `@use … as *` puts the members of a module, which may rename
    /// what it forwards, into the global scope.
    pub fn uses_global_module(&self) -> bool {
        self.namespaces
            .iter()
            .any(|(namespace, _)| namespace.is_none())
    }

    /// Every definition of `name` in the workspace.
    pub fn definitions(&self, name: &str) -> Result<Vec<MixinDefinition>> {
        let normalized = normalize_variable_name(name);
        let mut result: Vec<MixinDefinition> = self
            .analysis
            .definitions
            .iter()
            .filter(|definition| normalize_variable_name(&definition.name) == normalized)
            .cloned()
            .collect();
        result.extend(
            self.index
                .mixin_definitions(name)?
                .into_iter()
                .filter(|definition| !self.is_open(&definition.file)),
        );
        Ok(result)
    }

    /// The mixins an include can name behind `namespace`, those of the open
    /// document first.
    pub fn available(&self, namespace: Option<&str>) -> Result<Vec<MixinDefinition>> {
        let source = self.namespace_source(namespace);
        if matches!(source, MixinSource::UnknownModule | MixinSource::BuiltIn) {
            return Ok(Vec::new());
        }
        let mut result = self.analysis.definitions.clone();
        result.extend(
            self.index
                .all_mixin_definitions()?
                .into_iter()
                .filter(|definition| {
                    !self.is_open(&definition.file)
                        && shares_style_area(&definition.file, self.path)
                }),
        );
        if let MixinSource::Module(url) = &source
            && result
                .iter()
                .any(|definition| is_module_file(&definition.file, url))
        {
            // Otherwise the module only forwards mixins of other files.
            result.retain(|definition| is_module_file(&definition.file, url));
        }
        Ok(result)
    }

    /// The includes of `name` in stylesheets compiled with this one.
    pub fn usages(&self, name: &str) -> Result<Vec<MixinUsage>> {
        let normalized = normalize_variable_name(name);
        let mut result: Vec<MixinUsage> = self
            .analysis
            .includes
            .iter()
            .filter(|include| {
                normalize_variable_name(&include.usage.name) == normalized
                    && self.source(include) != MixinSource::BuiltIn
            })
            .map(|include| include.usage.clone())
            .collect();
        result.extend(self.index.mixin_usages(name)?.into_iter().filter(|usage| {
            !self.is_open(&usage.file) && shares_style_area(&usage.file, self.path)
        }));
        Ok(result)
    }

    /// The definitions `include` can resolve to.
    pub fn candidates(
        &self,
        include: &MixinInclude,
        definitions: &[MixinDefinition],
    ) -> Vec<MixinDefinition> {
        let source = self.source(include);
        definitions
            .iter()
            .filter(|definition| shares_style_area(&definition.file, self.path))
            .filter(|definition| match &source {
                MixinSource::Global => true,
                MixinSource::Module(url) => is_module_file(&definition.file, url),
                MixinSource::UnknownModule | MixinSource::BuiltIn => false,
            })
            .cloned()
            .collect()
    }
}

/// Whether `offset` is on `range` or directly behind it, where an editor
/// puts the cursor after a name.
fn touches(range: ByteRange, offset: u32) -> bool {
    offset >= range.start && offset <= range.end
}

/// The location of an occurrence, computed from the live lines when it is in
/// the open document.
pub(crate) fn location(
    file: &str,
    range: ByteRange,
    (start, end): (SourcePosition, SourcePosition),
    current_path: &str,
    current_lines: &LineIndex,
) -> protocol::Location {
    let position = |position: SourcePosition| protocol::Position {
        line: position.line,
        character: position.character,
    };
    protocol::Location {
        uri: swlsp_uriutil::file_uri(file),
        range: if file == current_path {
            swlsp_lsp::protocol_range(current_lines, range.into())
        } else {
            protocol::Range {
                start: position(start),
                end: position(end),
            }
        },
    }
}
