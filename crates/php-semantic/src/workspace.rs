//! Public handles for compact workspace graphs: projection, persistence,
//! batch canonicalization, and lazy summary restoration.

use std::fmt;
use std::sync::Arc;

use crate::canon::{Canon, SharedTypeCanon};
use crate::codec;
use crate::document::Document;
use crate::packed::PackedDocument;
use crate::str::Str;
use crate::view::SymbolView;

/// An opaque, immutable declaration/reference graph of one file, ready for
/// workspace publication and persistence.
pub struct WorkspaceGraph {
    pub(crate) document: PackedDocument,
}

impl fmt::Debug for WorkspaceGraph {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkspaceGraph")
            .field("path", &self.path())
            .field("symbols", &self.document.symbols.len())
            .field("references", &self.document.references.len())
            .finish()
    }
}

/// Error returned by a [`WorkspaceGraphLoader`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct LoadError(String);

impl LoadError {
    pub fn new(message: impl Into<String>) -> Self {
        LoadError(message.into())
    }
}

/// Resolves one persisted graph by source path. Warm cache restoration and
/// cold indexing summaries keep declaration cores, hierarchy edges, and
/// reference Bloom filters resident, loading signatures, metadata, and
/// references through this loader only when requested. The loader is called on
/// every detail access of an unpinned summary, so implementations should
/// cache recently used graphs.
pub trait WorkspaceGraphLoader: Send + Sync {
    fn load_workspace_graph(&self, path: &str) -> Result<Arc<WorkspaceGraph>, LoadError>;

    /// Optional fast path: visits decompressed binary codec bytes for each
    /// requested `path` (skipping missing paths). Lets [`crate::Snapshot`]
    /// stream references without decoding symbols, interning reference
    /// strings, or evicting cached detail graphs.
    ///
    /// Return `Ok(false)` to fall back to [`Self::load_workspace_graph`].
    fn visit_encoded_graphs(
        &self,
        _paths: &[&str],
        _visit: &mut dyn FnMut(&str, &[u8]),
    ) -> Result<bool, LoadError> {
        Ok(false)
    }
}

impl WorkspaceGraph {
    /// Packs a document that is already a workspace projection (or any
    /// document whose full content should be retained) without
    /// canonicalizing its values.
    pub fn pack_owned(document: Document) -> WorkspaceGraph {
        WorkspaceGraph {
            document: PackedDocument::pack(&document, false),
        }
    }

    /// The retained workspace projection of a full semantic document,
    /// canonicalized on its own. File-local declarations and variable
    /// references are omitted.
    pub fn project(document: &Document) -> WorkspaceGraph {
        let mut graph = WorkspaceGraph::project_borrowed(document);
        let mut detacher = WorkspaceGraphDetacher::new();
        detacher.detach_owned(&mut graph);
        graph
    }

    /// The workspace projection without canonicalization; run it through a
    /// batch [`WorkspaceGraphDetacher`] before publication so equal values are
    /// shared across the batch.
    pub fn project_borrowed(document: &Document) -> WorkspaceGraph {
        WorkspaceGraph {
            document: PackedDocument::pack(document, true),
        }
    }

    /// Projects `document` into a lazy summary graph backed by `loader` and
    /// returns the complete encoded binary cache payload (including details)
    /// without retaining symbol details in memory or interning parameter names.
    ///
    /// Persist the returned bytes before publishing the summary graph so
    /// subsequent detail reads succeed through `loader`.
    pub fn project_summary_and_encode(
        document: &Document,
        loader: Arc<dyn WorkspaceGraphLoader>,
    ) -> (WorkspaceGraph, Vec<u8>) {
        let packed = PackedDocument::pack_summary(document, loader);
        let encoded = codec::encode_summary_with_source(&packed, document);
        (WorkspaceGraph { document: packed }, encoded)
    }

    pub fn path(&self) -> &str {
        &self.document.path
    }

    /// A defensive public document view of the graph.
    pub fn document(&self) -> Document {
        self.document.materialize()
    }

    /// Visits the compact declarations without materializing symbols.
    pub fn visit_symbol_views(&self, mut visit: impl FnMut(SymbolView<'_>) -> bool) -> bool {
        (0..self.document.symbols.len() as u32)
            .all(|index| visit(SymbolView::packed(&self.document, index)))
    }

    /// Serializes the graph in the versioned binary cache format.
    pub fn encode(&self) -> Vec<u8> {
        codec::encode(&self.document)
    }

    /// Decodes a graph written by [`WorkspaceGraph::encode`].
    pub fn decode(bytes: &[u8]) -> Result<WorkspaceGraph, codec::DecodeError> {
        WorkspaceGraphDecoder::new().decode(bytes)
    }

    pub(crate) fn packed(&self) -> &PackedDocument {
        &self.document
    }

    /// Number of retained declarations.
    pub fn symbol_count(&self) -> usize {
        self.document.symbols.len()
    }

    /// Number of retained references.
    pub fn reference_count(&self) -> usize {
        self.document.references.len()
    }

    /// Whether signatures and metadata are loaded on demand.
    pub fn is_summary(&self) -> bool {
        self.document.lazy.is_some()
    }
}

/// Canonicalizes graphs of one scanner batch so equal values are shared
/// across all committed files. Not safe for concurrent use.
#[derive(Default)]
pub struct WorkspaceGraphDetacher {
    canon: Canon,
}

impl WorkspaceGraphDetacher {
    pub fn new() -> Self {
        Self::default()
    }

    /// `expected_types` is an allocation hint.
    pub fn with_capacity(expected_types: usize) -> Self {
        WorkspaceGraphDetacher {
            canon: Canon::with_capacity(expected_types),
        }
    }

    pub fn detach_owned(&mut self, graph: &mut WorkspaceGraph) {
        graph.document.canonicalize(&mut self.canon);
    }

    /// Releases construction-only tables.
    pub fn finish(self) {}
}

/// Decodes a stream of graphs, sharing parsed types across them. Keep one
/// decoder per bounded restore phase and drop (or [`clear`](Self::clear)) it
/// afterwards.
#[derive(Default)]
pub struct WorkspaceGraphDecoder {
    pub(crate) canon: Canon,
    pub(crate) shared: Option<Arc<SharedTypeCanon>>,
    pub(crate) type_cache: rustc_hash::FxHashMap<Box<str>, swlsp_php_types::Type>,
    pub(crate) loader_box: Option<Arc<crate::packed::LoaderBox>>,
}

impl WorkspaceGraphDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn with_shared(shared: Arc<SharedTypeCanon>) -> Self {
        Self {
            canon: Canon::default(),
            shared: Some(shared),
            type_cache: rustc_hash::FxHashMap::default(),
            loader_box: None,
        }
    }

    pub fn clear(&mut self) {
        *self = WorkspaceGraphDecoder::default();
    }

    pub(crate) fn text_str(&mut self, value: &str) -> Str {
        match &self.shared {
            Some(shared) => shared.text_str(value),
            None => {
                use crate::canon::CanonSink;
                self.canon.text_str(value)
            }
        }
    }

    pub(crate) fn parse_persisted_type(
        &mut self,
        text: &str,
    ) -> Result<swlsp_php_types::Type, codec::DecodeError> {
        if let Some(value) = self.type_cache.get(text) {
            return Ok(value.clone());
        }
        let canonical = match &self.shared {
            Some(shared) => shared.parse_persisted(text)?,
            None => {
                use crate::canon::CanonSink;
                let parsed = swlsp_php_types::parse_persisted(text).map_err(|parse| {
                    codec::DecodeError(format!("parse persisted PHP type {text:?}: {parse}"))
                })?;
                self.canon.ty(&parsed)
            }
        };
        self.type_cache.insert(text.into(), canonical.clone());
        Ok(canonical)
    }

    pub(crate) fn loader_box(
        &mut self,
        loader: Arc<dyn WorkspaceGraphLoader>,
    ) -> Arc<crate::packed::LoaderBox> {
        if let Some(cached) = &self.loader_box
            && cached.is_same(&loader)
        {
            return cached.clone();
        }
        let boxed = crate::packed::LoaderBox::for_loader(loader);
        self.loader_box = Some(boxed.clone());
        boxed
    }

    /// Decodes a complete graph.
    pub fn decode(&mut self, bytes: &[u8]) -> Result<WorkspaceGraph, codec::DecodeError> {
        let document = codec::decode(bytes, self, None)?;
        Ok(WorkspaceGraph { document })
    }

    /// Decodes declaration cores, hierarchy edges, and reference Bloom filters
    /// while deferring signatures, metadata, and references to `loader`.
    pub fn decode_summary(
        &mut self,
        bytes: &[u8],
        loader: Arc<dyn WorkspaceGraphLoader>,
    ) -> Result<WorkspaceGraph, codec::DecodeError> {
        let document = codec::decode(bytes, self, Some(loader))?;
        Ok(WorkspaceGraph { document })
    }
}
