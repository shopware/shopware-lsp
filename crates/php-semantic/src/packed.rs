//! The compact retained declaration graph of one source file.
//!
//! Published workspace snapshots keep only [`PackedDocument`]s. Core
//! declaration strings are [`Atom`]s of the document's generation, ranges and modifiers are
//! bit-packed, and infrequent collections live in shared immutable side
//! records. Rare values that do not fit the compact encoding fall back to
//! exact sparse side tables, so packing is lossless.

use std::cell::RefCell;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Weak};

use swlsp_php_types::Type;

use crate::str::Str;
use swlsp_syntax::TextRange;

use crate::atom::{Atom, Generation, empty_name, hash_str, target_generation, with_generation};
use crate::call_contract::{CallContract, clone_call_contracts};
use crate::document::{Document, NameKind, Reference};
use crate::references::{PackedReferences, ReferenceBloom};
use crate::symbol::{
    Attribute, AttributeValue, Flags, Parameter, Shared, SignatureExtras, Symbol, SymbolHierarchy,
    SymbolId, SymbolKind, SymbolMetadata, TraitAlias, Visibility, write_lower_identifier,
    write_named_symbol_id,
};
use crate::workspace::WorkspaceGraphLoader;

/// Thin wrapper around a shared [`WorkspaceGraphLoader`] trait object so every
/// lazy [`PackedDocument`] holds an 8-byte `Arc` instead of a 16-byte fat pointer.
pub(crate) struct LoaderBox(Arc<dyn WorkspaceGraphLoader>);

impl LoaderBox {
    pub fn for_loader(loader: Arc<dyn WorkspaceGraphLoader>) -> Arc<Self> {
        static CACHE: Mutex<Option<Weak<LoaderBox>>> = Mutex::new(None);
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = cache.as_ref().and_then(Weak::upgrade)
            && Arc::ptr_eq(&existing.0, &loader)
        {
            return existing;
        }
        let boxed = Arc::new(LoaderBox(loader));
        *cache = Some(Arc::downgrade(&boxed));
        boxed
    }

    pub fn is_same(&self, loader: &Arc<dyn WorkspaceGraphLoader>) -> bool {
        Arc::ptr_eq(&self.0, loader)
    }

    pub fn as_loader(&self) -> &dyn WorkspaceGraphLoader {
        self.0.as_ref()
    }
}

/// Lazily loaded signature, metadata, and reference payload of a summary graph.
///
/// Uses an 8-byte thin `Arc<LoaderBox>` and an 8-byte lock-free once-set
/// `AtomicPtr<WorkspaceGraph>` so `Option<LazyDetails>` fits in 16 bytes.
pub(crate) struct LazyDetails {
    loader: Arc<LoaderBox>,
    pinned: AtomicPtr<crate::workspace::WorkspaceGraph>,
}

// SAFETY: `loader` is `Arc<LoaderBox>` (`Send + Sync`) and `pinned` holds an
// immutable `Arc<WorkspaceGraph>` raw pointer (`Send + Sync`), published once
// with `AcqRel` and reclaimed only in `Drop`.
unsafe impl Send for LazyDetails {}
unsafe impl Sync for LazyDetails {}

impl LazyDetails {
    pub fn new(loader: Arc<dyn WorkspaceGraphLoader>) -> Self {
        Self::from_box(LoaderBox::for_loader(loader))
    }

    pub fn from_box(loader: Arc<LoaderBox>) -> Self {
        Self {
            loader,
            pinned: AtomicPtr::new(std::ptr::null_mut()),
        }
    }

    pub fn loader(&self) -> &dyn WorkspaceGraphLoader {
        self.loader.as_loader()
    }

    pub fn loader_ptr_key(&self) -> usize {
        Arc::as_ptr(&self.loader) as usize
    }

    pub fn pinned(&self) -> Option<Arc<crate::workspace::WorkspaceGraph>> {
        let ptr = self.pinned.load(Ordering::Acquire);
        if ptr.is_null() {
            return None;
        }
        // SAFETY: `ptr` was created with `Arc::into_raw` and remains valid
        // until `Drop`, which cannot run while `&self` is borrowed.
        unsafe {
            Arc::increment_strong_count(ptr);
            Some(Arc::from_raw(ptr))
        }
    }

    pub fn pinned_ref(&self) -> Option<&crate::workspace::WorkspaceGraph> {
        let ptr = self.pinned.load(Ordering::Acquire);
        if ptr.is_null() {
            None
        } else {
            // SAFETY: once published, `ptr` stays valid until `self` is dropped.
            Some(unsafe { &*ptr })
        }
    }

    pub fn pin(&self, graph: Arc<crate::workspace::WorkspaceGraph>) {
        let raw = Arc::into_raw(graph) as *mut crate::workspace::WorkspaceGraph;
        if self
            .pinned
            .compare_exchange(
                std::ptr::null_mut(),
                raw,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            // Another thread won the race; release our unused `Arc`.
            // SAFETY: `raw` came from `Arc::into_raw` above and was never stored.
            unsafe { drop(Arc::from_raw(raw)) };
        }
    }

    pub fn rehomed(
        &self,
        generation: &Arc<Generation>,
        canon: &mut impl crate::canon::CanonSink,
    ) -> Self {
        let next = Self::from_box(self.loader.clone());
        if let Some(graph) = self.pinned_ref() {
            next.pin(Arc::new(crate::workspace::WorkspaceGraph {
                document: graph.document.rehome_with(generation, canon),
            }));
        }
        next
    }
}

impl Drop for LazyDetails {
    fn drop(&mut self) {
        let ptr = *self.pinned.get_mut();
        if !ptr.is_null() {
            // SAFETY: exclusive access in `Drop`; `ptr` came from `Arc::into_raw`.
            unsafe { drop(Arc::from_raw(ptr)) };
        }
    }
}

/// Rare document-level metadata moved out of [`PackedDocument`] so common
/// persisted workspace files pay only 8 bytes instead of 64 bytes inline.
pub(crate) struct DocumentExtras {
    pub version: i64,
    pub workspace_revision: u64,
    /// Exact ranges of symbols whose ranges do not fit the compact encoding,
    /// sorted by symbol index.
    pub range_extras: Box<[(u32, [TextRange; 3])]>,
    /// Exact types of symbols with more than two distinct non-unknown types,
    /// sorted by symbol index.
    pub type_extras: Box<[(u32, [Type; 4])]>,
    pub call_contracts: Box<[CallContract]>,
}

/// Rare generic inheritance edges and trait adaptations stored off-line from
/// [`PackedHierarchy`].
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PackedHierarchyExtras {
    pub extends_types: Box<[Type]>,
    pub implements_types: Box<[Type]>,
    pub trait_types: Box<[Type]>,
    pub aliases: Box<[TraitAlias]>,
}

/// Compact retained hierarchy edges of a class-like symbol (32 bytes).
///
/// Most PHP classes declare a single `extends`, `implements`, or trait edge
/// with no generic PHPDoc types or trait aliases; those stay inline with no
/// secondary slice allocation.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PackedHierarchy {
    SingleExtends(Str),
    SingleImplements(Str),
    SingleTrait(Str),
    Full {
        /// Contiguous `[extends..., implements..., traits...]`.
        names: Box<[Str]>,
        extends_len: u16,
        implements_len: u16,
        extras: Option<Box<PackedHierarchyExtras>>,
    },
}

impl PackedHierarchy {
    pub fn from_parts(
        extends: Vec<Str>,
        implements: Vec<Str>,
        traits: Vec<Str>,
        extends_types: Vec<Type>,
        implements_types: Vec<Type>,
        trait_types: Vec<Type>,
        aliases: Vec<TraitAlias>,
    ) -> Option<Box<Self>> {
        let has_extras = !extends_types.is_empty()
            || !implements_types.is_empty()
            || !trait_types.is_empty()
            || !aliases.is_empty();
        if !has_extras {
            match (extends.len(), implements.len(), traits.len()) {
                (0, 0, 0) => return None,
                (1, 0, 0) => {
                    return Some(Box::new(Self::SingleExtends(
                        extends.into_iter().next().expect("checked len"),
                    )));
                }
                (0, 1, 0) => {
                    return Some(Box::new(Self::SingleImplements(
                        implements.into_iter().next().expect("checked len"),
                    )));
                }
                (0, 0, 1) => {
                    return Some(Box::new(Self::SingleTrait(
                        traits.into_iter().next().expect("checked len"),
                    )));
                }
                _ => {}
            }
        }
        let extends_len = u16::try_from(extends.len()).expect("hierarchy extends exceed u16");
        let implements_len =
            u16::try_from(implements.len()).expect("hierarchy implements exceed u16");
        let mut names = Vec::with_capacity(extends.len() + implements.len() + traits.len());
        names.extend(extends);
        names.extend(implements);
        names.extend(traits);
        let extras = has_extras.then(|| {
            Box::new(PackedHierarchyExtras {
                extends_types: extends_types.into_boxed_slice(),
                implements_types: implements_types.into_boxed_slice(),
                trait_types: trait_types.into_boxed_slice(),
                aliases: aliases.into_boxed_slice(),
            })
        });
        Some(Box::new(Self::Full {
            names: names.into_boxed_slice(),
            extends_len,
            implements_len,
            extras,
        }))
    }

    pub fn from_symbol_hierarchy(hierarchy: &SymbolHierarchy) -> Option<Box<Self>> {
        Self::from_parts(
            hierarchy.extends.clone(),
            hierarchy.implements.clone(),
            hierarchy.traits.clone(),
            hierarchy.extends_types.clone(),
            hierarchy.implements_types.clone(),
            hierarchy.trait_types.clone(),
            hierarchy.aliases.clone(),
        )
    }

    pub fn extends(&self) -> &[Str] {
        match self {
            Self::SingleExtends(name) => std::slice::from_ref(name),
            Self::SingleImplements(_) | Self::SingleTrait(_) => &[],
            Self::Full {
                names, extends_len, ..
            } => &names[..usize::from(*extends_len)],
        }
    }

    pub fn implements(&self) -> &[Str] {
        match self {
            Self::SingleImplements(name) => std::slice::from_ref(name),
            Self::SingleExtends(_) | Self::SingleTrait(_) => &[],
            Self::Full {
                names,
                extends_len,
                implements_len,
                ..
            } => {
                let start = usize::from(*extends_len);
                &names[start..start + usize::from(*implements_len)]
            }
        }
    }

    pub fn traits(&self) -> &[Str] {
        match self {
            Self::SingleTrait(name) => std::slice::from_ref(name),
            Self::SingleExtends(_) | Self::SingleImplements(_) => &[],
            Self::Full {
                names,
                extends_len,
                implements_len,
                ..
            } => &names[usize::from(*extends_len) + usize::from(*implements_len)..],
        }
    }

    pub fn extends_types(&self) -> &[Type] {
        match self {
            Self::Full {
                extras: Some(extras),
                ..
            } => &extras.extends_types,
            _ => &[],
        }
    }

    pub fn implements_types(&self) -> &[Type] {
        match self {
            Self::Full {
                extras: Some(extras),
                ..
            } => &extras.implements_types,
            _ => &[],
        }
    }

    pub fn trait_types(&self) -> &[Type] {
        match self {
            Self::Full {
                extras: Some(extras),
                ..
            } => &extras.trait_types,
            _ => &[],
        }
    }

    pub fn aliases(&self) -> &[TraitAlias] {
        match self {
            Self::Full {
                extras: Some(extras),
                ..
            } => &extras.aliases,
            _ => &[],
        }
    }

    pub fn materialize(&self) -> SymbolHierarchy {
        SymbolHierarchy {
            extends: self.extends().to_vec(),
            implements: self.implements().to_vec(),
            traits: self.traits().to_vec(),
            extends_types: self.extends_types().to_vec(),
            implements_types: self.implements_types().to_vec(),
            trait_types: self.trait_types().to_vec(),
            aliases: self.aliases().to_vec(),
        }
    }

    pub fn estimated_bytes(&self) -> usize {
        let mut bytes = std::mem::size_of::<Self>();
        if let Self::Full { names, extras, .. } = self {
            bytes += names.len() * std::mem::size_of::<Str>();
            if let Some(extras) = extras {
                bytes += std::mem::size_of::<PackedHierarchyExtras>()
                    + (extras.extends_types.len()
                        + extras.implements_types.len()
                        + extras.trait_types.len())
                        * std::mem::size_of::<Type>()
                    + extras.aliases.len() * std::mem::size_of::<TraitAlias>();
            }
        }
        bytes
    }
}

/// How a [`PackedDocument`] retains its reference table.
///
/// Summary documents store only the reference count and adaptive Bloom filter
/// (64 bytes inline for typical files, or a small power-of-two slice for huge
/// files) and stream matching files from SQLite on demand.
#[derive(Debug, Default)]
pub(crate) enum DocumentReferences {
    #[default]
    Empty,
    Inline(Box<PackedReferences>),
    LazySmall {
        count: u32,
        bloom: [u64; 8],
    },
    LazyLarge {
        count: u32,
        bloom: Box<[u64]>,
    },
}

impl DocumentReferences {
    pub fn from_packed(references: PackedReferences) -> Self {
        if references.is_empty() {
            DocumentReferences::Empty
        } else {
            DocumentReferences::Inline(Box::new(references))
        }
    }

    pub fn lazy(count: u32, bloom: ReferenceBloom) -> Self {
        if count == 0 {
            return DocumentReferences::Empty;
        }
        match bloom {
            ReferenceBloom::Small(words) => DocumentReferences::LazySmall {
                count,
                bloom: words,
            },
            ReferenceBloom::Large(words) => DocumentReferences::LazyLarge {
                count,
                bloom: words,
            },
        }
    }

    pub fn len(&self) -> usize {
        match self {
            DocumentReferences::Empty => 0,
            DocumentReferences::Inline(packed) => packed.len(),
            DocumentReferences::LazySmall { count, .. }
            | DocumentReferences::LazyLarge { count, .. } => *count as usize,
        }
    }

    pub fn is_lazy(&self) -> bool {
        matches!(
            self,
            DocumentReferences::LazySmall { .. } | DocumentReferences::LazyLarge { .. }
        )
    }

    pub fn bloom_words(&self) -> Option<&[u64]> {
        match self {
            DocumentReferences::Empty => None,
            DocumentReferences::Inline(packed) => Some(packed.bloom.words()),
            DocumentReferences::LazySmall { bloom, .. } => Some(bloom),
            DocumentReferences::LazyLarge { bloom, .. } => Some(bloom),
        }
    }

    pub fn inline(&self) -> Option<&PackedReferences> {
        match self {
            DocumentReferences::Inline(packed) => Some(packed),
            DocumentReferences::Empty
            | DocumentReferences::LazySmall { .. }
            | DocumentReferences::LazyLarge { .. } => None,
        }
    }

    pub fn rehomed(&self) -> Self {
        match self {
            DocumentReferences::Empty => DocumentReferences::Empty,
            DocumentReferences::Inline(packed) => {
                DocumentReferences::Inline(Box::new(packed.rehomed()))
            }
            DocumentReferences::LazySmall { count, bloom } => DocumentReferences::LazySmall {
                count: *count,
                bloom: *bloom,
            },
            DocumentReferences::LazyLarge { count, bloom } => DocumentReferences::LazyLarge {
                count: *count,
                bloom: bloom.clone(),
            },
        }
    }

    pub fn canonicalize(&mut self, canon: &mut impl crate::canon::CanonSink) {
        if let DocumentReferences::Inline(packed) = self {
            packed.canonicalize(canon);
        }
    }
}

pub(crate) struct PackedDocument {
    pub path: Str,
    pub namespace: Atom,
    pub symbols: Box<[PackedSymbol]>,
    pub extras: Option<Box<DocumentExtras>>,
    pub references: DocumentReferences,
    pub lazy: Option<LazyDetails>,
    /// The interner generation of every atom in this document; keeps it
    /// alive while the document is reachable.
    pub generation: Arc<Generation>,
}

/// Signature and metadata side record of a function-like or annotated
/// declaration. Shared between the packed graph and decoded summaries.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct SymbolDetail {
    pub method_body_hash: u64,
    pub parameters: Box<[PackedParameter]>,
    pub signature: Shared<SignatureExtras>,
    pub metadata: Shared<SymbolMetadata>,
}

/// 72 bytes; see the module documentation.
///
/// Declaration IDs that [`crate::new_symbol_id`] derives from the kind and
/// fully qualified name (almost all of them) are not stored: `id` caches
/// the atom of a derived ID once a caller needs it as a string, so IDs that
/// are only hashed and compared while indexing never enter the atom table.
/// Member names of the form `<owner>::<name>` (`::$<name>` for properties)
/// store only the owner, which is the class name or container ID that is
/// interned anyway.
pub(crate) struct PackedSymbol {
    /// The stored ID atom, or the cached atom of a derived ID (0 until
    /// first use).
    id: AtomicU32,
    pub name: Atom,
    /// The fully qualified name, or its owner prefix (`MEMBER_NAME`).
    fully_qualified: Atom,
    pub container: Atom,
    start: u32,
    end: u32,
    selection: u32,
    body: u32,
    types: [Type; 2],
    pub hierarchy: Option<Box<PackedHierarchy>>,
    pub detail: Option<Arc<SymbolDetail>>,
    /// flags(13) | kind(4) | visibility(2) | write visibility(2) |
    /// has-write-visibility(1) | lazy-detail(1) | range-extra(1) |
    /// type selectors(8).
    bits: u32,
    /// `DERIVED_ID` | `MEMBER_NAME` | `INFERRED_RETURN` | `SOFT_ABSTRACT` | `EMPTY_BODY`;
    /// lives in what was
    /// padding.
    derived: u8,
}

const DERIVED_ID: u8 = 1;
const MEMBER_NAME: u8 = 2;
/// [`Flags::INFERRED_RETURN`], which does not fit the 13 flag bits.
const INFERRED_RETURN: u8 = 4;
/// [`Flags::SOFT_ABSTRACT`], likewise.
const SOFT_ABSTRACT: u8 = 8;
/// [`Flags::EMPTY_BODY`], likewise.
const EMPTY_BODY: u8 = 16;

const FLAG_BITS: u32 = 13;
const FLAG_MASK: u32 = (1 << FLAG_BITS) - 1;
const KIND_SHIFT: u32 = 13;
const VISIBILITY_SHIFT: u32 = 17;
const WRITE_VISIBILITY_SHIFT: u32 = 19;
const HAS_WRITE_VISIBILITY: u32 = 1 << 21;
const LAZY_DETAIL: u32 = 1 << 22;
const RANGE_EXTRA: u32 = 1 << 23;
const SELECTOR_SHIFT: u32 = 24;

/// Type field selectors: unknown, first slot, second slot, side table.
const TYPE_UNKNOWN: u32 = 0;
const TYPE_SLOT0: u32 = 1;
const TYPE_SLOT1: u32 = 2;
const TYPE_EXTRA: u32 = 3;

const EMPTY_SUBRANGE: u32 = u32::MAX;

fn range_parts(range: TextRange) -> (u32, u32) {
    (range.start().into(), range.end().into())
}

fn text_range(start: u32, end: u32) -> TextRange {
    if end < start {
        // TextRange cannot represent inverted ranges; the binder never
        // produces them for declarations.
        return TextRange::new(start.into(), start.into());
    }
    TextRange::new(start.into(), end.into())
}

fn compact_subrange(start: u32, range: TextRange) -> Option<u32> {
    if range == TextRange::default() {
        return Some(EMPTY_SUBRANGE);
    }
    let (sub_start, sub_end) = range_parts(range);
    let offset = sub_start.checked_sub(start)?;
    let length = sub_end - sub_start;
    if offset >= u32::from(u16::MAX) || length > u32::from(u16::MAX) {
        return None;
    }
    Some(offset << 16 | length)
}

fn expand_subrange(start: u32, packed: u32) -> TextRange {
    if packed == EMPTY_SUBRANGE {
        return TextRange::default();
    }
    let sub_start = start + (packed >> 16);
    text_range(sub_start, sub_start + (packed & 0xFFFF))
}

thread_local! {
    /// Reusable buffers for deriving IDs; a pool because comparisons nest.
    static ID_BUFFERS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn with_id_buffer<R>(write: impl FnOnce(&mut String), use_id: impl FnOnce(&str) -> R) -> R {
    let mut buffer = ID_BUFFERS
        .with(|buffers| buffers.borrow_mut().pop())
        .unwrap_or_default();
    buffer.clear();
    write(&mut buffer);
    let result = use_id(&buffer);
    ID_BUFFERS.with(|buffers| buffers.borrow_mut().push(buffer));
    result
}

/// How a packed declaration's ID is represented.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PackedId {
    /// Derived from the kind and fully qualified name.
    Derived,
    Stored(Atom),
}

impl PackedId {
    /// `id` as stored for a declaration with `kind` and `fully_qualified`,
    /// interning it only when it cannot be derived.
    pub fn new(id: &str, kind: SymbolKind, fully_qualified: &str) -> PackedId {
        if PackedId::derivable(id, kind, fully_qualified) {
            PackedId::Derived
        } else {
            PackedId::Stored(Atom::intern(id))
        }
    }

    pub fn derivable(id: &str, kind: SymbolKind, fully_qualified: &str) -> bool {
        !fully_qualified.is_empty()
            && with_id_buffer(
                |buffer| write_named_symbol_id(buffer, kind, fully_qualified),
                |derived| derived == id,
            )
    }
}

/// How a packed declaration's fully qualified name is represented.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PackedName {
    Stored(Atom),
    /// `<owner>::<name>`, or `<owner>::$<name>` for a property.
    Member(Atom),
}

impl PackedName {
    /// The representation of `fully_qualified` for a declaration; members
    /// whose name is derivable store only their owner prefix.
    pub fn new(fully_qualified: &str, kind: SymbolKind, name: &str, container: &str) -> PackedName {
        match PackedName::member_owner(fully_qualified, kind, name, container) {
            Some(owner) => PackedName::Member(Atom::intern(owner)),
            None => PackedName::Stored(Atom::intern(fully_qualified)),
        }
    }

    pub fn member_owner<'a>(
        fully_qualified: &'a str,
        kind: SymbolKind,
        name: &str,
        container: &str,
    ) -> Option<&'a str> {
        if container.is_empty() || !kind.is_member() || name.is_empty() {
            return None;
        }
        let owner = fully_qualified
            .strip_suffix(name)?
            .strip_suffix(member_separator(kind))?;
        (!owner.is_empty()).then_some(owner)
    }
}

fn member_separator(kind: SymbolKind) -> &'static str {
    if kind == SymbolKind::Property {
        "::$"
    } else {
        "::"
    }
}

impl PackedSymbol {
    fn has(&self, flag: u8) -> bool {
        self.derived & flag != 0
    }

    /// This symbol with its atoms in the pinned generation. Hierarchy and
    /// detail are re-interned by the document's canonicalization.
    fn rehomed(&self) -> PackedSymbol {
        let id = if self.has(DERIVED_ID) {
            // Re-derived (and re-interned) on demand.
            0
        } else {
            Atom::from_raw(self.id.load(Ordering::Relaxed))
                .in_target()
                .raw()
        };
        PackedSymbol {
            id: AtomicU32::new(id),
            name: self.name.in_target(),
            fully_qualified: self.fully_qualified.in_target(),
            container: self.container.in_target(),
            start: self.start,
            end: self.end,
            selection: self.selection,
            body: self.body,
            types: self.types.clone(),
            hierarchy: self.hierarchy.clone(),
            detail: self.detail.clone(),
            bits: self.bits,
            derived: self.derived,
        }
    }

    /// The fully qualified name. A derived member name is interned on each
    /// call that needs it; [`PackedSymbol::with_fully_qualified`] does not
    /// intern.
    pub fn fully_qualified(&self) -> Atom {
        if !self.has(MEMBER_NAME) {
            return self.fully_qualified;
        }
        self.with_fully_qualified(|name| self.fully_qualified.intern_like(name))
    }

    /// The stored name of a non-member declaration (name indexes hold only
    /// global declarations, whose names are never derived).
    pub fn global_name(&self) -> &'static str {
        debug_assert!(!self.has(MEMBER_NAME));
        self.fully_qualified.as_str()
    }

    pub fn with_fully_qualified<R>(&self, use_name: impl FnOnce(&str) -> R) -> R {
        if !self.has(MEMBER_NAME) {
            return use_name(self.fully_qualified.as_str());
        }
        with_id_buffer(
            |buffer| {
                buffer.push_str(self.fully_qualified.as_str());
                buffer.push_str(member_separator(self.kind()));
                buffer.push_str(self.name.as_str());
            },
            use_name,
        )
    }

    /// The fully qualified name as an owned string; allocates for a derived
    /// member name instead of growing the atom table.
    pub fn fully_qualified_value(&self) -> Str {
        if !self.has(MEMBER_NAME) {
            return self.fully_qualified.name();
        }
        self.with_fully_qualified(|name| Str::from(name))
    }

    /// The stored ID or the cached derived one, without deriving.
    fn known_id(&self) -> Option<Atom> {
        let raw = self.id.load(Ordering::Relaxed);
        if !self.has(DERIVED_ID) || raw != 0 {
            return Some(Atom::from_raw(raw));
        }
        None
    }

    /// The interned ID. A derived ID is interned on first use.
    pub fn id(&self) -> Atom {
        if let Some(atom) = self.known_id() {
            return atom;
        }
        // A derived ID implies a non-empty fully qualified name (or owner),
        // whose generation is this document's.
        let atom = self.with_id(|id| self.fully_qualified.intern_like(id));
        self.id.store(atom.raw(), Ordering::Relaxed);
        atom
    }

    /// Calls `use_id` with the ID text without interning a derived ID.
    pub fn with_id<R>(&self, use_id: impl FnOnce(&str) -> R) -> R {
        match self.known_id() {
            Some(atom) => use_id(atom.as_str()),
            None => self.with_fully_qualified(|fully_qualified| {
                with_id_buffer(
                    |buffer| write_named_symbol_id(buffer, self.kind(), fully_qualified),
                    use_id,
                )
            }),
        }
    }

    /// The ID as an owned string; allocates for a derived ID that has not
    /// been interned instead of growing the atom table.
    pub fn id_value(&self) -> Str {
        match self.known_id() {
            Some(atom) => atom.name(),
            None => self.with_id(|id| Str::from(id)),
        }
    }

    pub fn id_eq(&self, value: &str) -> bool {
        self.with_id(|id| id == value)
    }

    pub fn id_hash(&self) -> u64 {
        self.with_id(hash_str)
    }

    pub fn same_id(&self, other: &PackedSymbol) -> bool {
        match (self.known_id(), other.known_id()) {
            (Some(left), Some(right)) => left == right,
            _ => self.with_id(|id| other.id_eq(id)),
        }
    }

    pub fn kind(&self) -> SymbolKind {
        SymbolKind::from_u8(((self.bits >> KIND_SHIFT) & 0xF) as u8).unwrap_or_default()
    }

    pub fn flags(&self) -> Flags {
        let mut flags = Flags(self.bits & FLAG_MASK);
        if self.derived & INFERRED_RETURN != 0 {
            flags.insert(Flags::INFERRED_RETURN);
        }
        if self.derived & SOFT_ABSTRACT != 0 {
            flags.insert(Flags::SOFT_ABSTRACT);
        }
        if self.derived & EMPTY_BODY != 0 {
            flags.insert(Flags::EMPTY_BODY);
        }
        flags
    }

    pub fn visibility(&self) -> Visibility {
        Visibility::from_u8(((self.bits >> VISIBILITY_SHIFT) & 0x3) as u8).unwrap_or_default()
    }

    pub fn write_visibility(&self) -> Visibility {
        Visibility::from_u8(((self.bits >> WRITE_VISIBILITY_SHIFT) & 0x3) as u8).unwrap_or_default()
    }

    pub fn has_write_visibility(&self) -> bool {
        self.bits & HAS_WRITE_VISIBILITY != 0
    }

    pub fn lazy_detail(&self) -> bool {
        self.bits & LAZY_DETAIL != 0
    }

    fn selector(&self, field: u32) -> u32 {
        (self.bits >> (SELECTOR_SHIFT + 2 * field)) & 0x3
    }

    pub fn has_range_extra(&self) -> bool {
        self.bits & RANGE_EXTRA != 0
    }

    pub fn has_type_extra(&self) -> bool {
        (0..4).any(|field| self.selector(field) == TYPE_EXTRA)
    }

    pub fn compact_range(&self) -> TextRange {
        text_range(self.start, self.end)
    }
}

impl PackedDocument {
    pub fn extras_from_parts(
        version: i64,
        workspace_revision: u64,
        range_extras: Vec<(u32, [TextRange; 3])>,
        type_extras: Vec<(u32, [Type; 4])>,
        call_contracts: Vec<CallContract>,
    ) -> Option<Box<DocumentExtras>> {
        if version == 0
            && workspace_revision == 0
            && range_extras.is_empty()
            && type_extras.is_empty()
            && call_contracts.is_empty()
        {
            return None;
        }
        Some(Box::new(DocumentExtras {
            version,
            workspace_revision,
            range_extras: range_extras.into_boxed_slice(),
            type_extras: type_extras.into_boxed_slice(),
            call_contracts: call_contracts.into_boxed_slice(),
        }))
    }

    pub fn version(&self) -> i64 {
        self.extras.as_deref().map_or(0, |extras| extras.version)
    }

    pub fn workspace_revision(&self) -> u64 {
        self.extras
            .as_deref()
            .map_or(0, |extras| extras.workspace_revision)
    }

    pub fn range_extras(&self) -> &[(u32, [TextRange; 3])] {
        self.extras
            .as_deref()
            .map_or(&[], |extras| &extras.range_extras)
    }

    pub fn type_extras(&self) -> &[(u32, [Type; 4])] {
        self.extras
            .as_deref()
            .map_or(&[], |extras| &extras.type_extras)
    }

    pub fn call_contracts(&self) -> &[CallContract] {
        self.extras
            .as_deref()
            .map_or(&[], |extras| &extras.call_contracts)
    }

    pub fn symbol(&self, index: u32) -> &PackedSymbol {
        &self.symbols[index as usize]
    }

    /// `[range, selection range, body range]` of a symbol.
    pub fn ranges(&self, index: u32) -> [TextRange; 3] {
        let symbol = self.symbol(index);
        if symbol.has_range_extra() {
            let range_extras = self.range_extras();
            if let Ok(position) = range_extras.binary_search_by_key(&index, |(key, _)| *key) {
                return range_extras[position].1;
            }
        }
        [
            symbol.compact_range(),
            expand_subrange(symbol.start, symbol.selection),
            expand_subrange(symbol.start, symbol.body),
        ]
    }

    pub fn range(&self, index: u32) -> TextRange {
        self.ranges(index)[0]
    }

    /// `[type, native type, doc type, return type]` of a symbol.
    pub fn types(&self, index: u32) -> [Type; 4] {
        let symbol = self.symbol(index);
        if symbol.has_type_extra() {
            let type_extras = self.type_extras();
            if let Ok(position) = type_extras.binary_search_by_key(&index, |(key, _)| *key) {
                return type_extras[position].1.clone();
            }
        }
        std::array::from_fn(|field| match symbol.selector(field as u32) {
            TYPE_SLOT0 => symbol.types[0].clone(),
            TYPE_SLOT1 => symbol.types[1].clone(),
            _ => Type::unknown(),
        })
    }

    /// The signature/metadata record of a symbol, loading a lazy summary's
    /// payload on demand. Load failures degrade to no details.
    pub fn detail(&self, index: u32) -> Option<Arc<SymbolDetail>> {
        let symbol = self.symbol(index);
        if let Some(detail) = &symbol.detail {
            return Some(detail.clone());
        }
        if !symbol.lazy_detail() {
            return None;
        }
        let full = self.full_graph().ok()?;
        let full_document = full.packed();
        let candidate = full_document
            .symbols
            .get(index as usize)
            .filter(|candidate| candidate.same_id(symbol))
            .or_else(|| {
                full_document
                    .symbols
                    .iter()
                    .find(|candidate| candidate.same_id(symbol))
            })?;
        candidate.detail.clone()
    }

    pub(crate) fn full_graph(
        &self,
    ) -> Result<Arc<crate::workspace::WorkspaceGraph>, crate::workspace::LoadError> {
        let Some(lazy) = &self.lazy else {
            return Err(crate::workspace::LoadError::new(format!(
                "load workspace graph {}: not lazy",
                self.path
            )));
        };
        if let Some(pinned) = lazy.pinned() {
            return Ok(pinned);
        }
        let graph = lazy.loader().load_workspace_graph(&self.path)?;
        if graph.path() != &*self.path {
            return Err(crate::workspace::LoadError::new(format!(
                "load workspace graph {}: got path {}",
                self.path,
                graph.path()
            )));
        }
        // A repository mutation may have pinned the old generation while this
        // lookup was in flight; prefer that immutable payload.
        if let Some(pinned) = lazy.pinned() {
            return Ok(pinned);
        }
        Ok(graph)
    }

    /// Pins the full persisted payload so this generation keeps serving it
    /// after the repository row is replaced or removed.
    pub(crate) fn pin_details(&self) -> Result<(), crate::workspace::LoadError> {
        let Some(lazy) = &self.lazy else {
            return Ok(());
        };
        if lazy.pinned_ref().is_some() {
            return Ok(());
        }
        let graph = self.full_graph()?;
        lazy.pin(graph);
        Ok(())
    }

    pub fn materialize_symbol(&self, index: u32) -> Symbol {
        let symbol = self.symbol(index);
        let [range, selection_range, body_range] = self.ranges(index);
        let [ty, native_type, doc_type, return_type] = self.types(index);
        let mut result = Symbol {
            id: SymbolId::new(symbol.id_value()),
            kind: symbol.kind(),
            name: symbol.name.name(),
            fully_qualified: symbol.fully_qualified_value(),
            container: SymbolId::from(symbol.container.name()),
            path: self.path.clone(),
            range,
            selection_range,
            body_range,
            visibility: symbol.visibility(),
            write_visibility: symbol.write_visibility(),
            has_write_visibility: symbol.has_write_visibility(),
            flags: symbol.flags(),
            ty,
            native_type,
            doc_type,
            return_type,
            parameters: Vec::new(),
            method_body_hash: 0,
            signature: Shared::default(),
            hierarchy: match &symbol.hierarchy {
                Some(hierarchy) => Shared::<SymbolHierarchy>::new(hierarchy.materialize()),
                None => Shared::default(),
            },
            metadata: Shared::default(),
        };
        if let Some(detail) = self.detail(index) {
            result.parameters = detail
                .parameters
                .iter()
                .map(|parameter| parameter.materialize(&result.id))
                .collect();
            result.method_body_hash = detail.method_body_hash;
            result.signature = detail.signature.clone();
            result.metadata = detail.metadata.clone();
        }
        result
    }

    /// Inline references when already resident (either non-lazy or pinned).
    pub(crate) fn resident_references(&self) -> Option<&PackedReferences> {
        match &self.references {
            DocumentReferences::Empty => None,
            DocumentReferences::Inline(packed) => Some(packed),
            DocumentReferences::LazySmall { .. } | DocumentReferences::LazyLarge { .. } => self
                .lazy
                .as_ref()
                .and_then(LazyDetails::pinned_ref)
                .and_then(|graph| graph.packed().references.inline()),
        }
    }

    /// The complete public document view of this graph.
    pub fn materialize(&self) -> Document {
        let references = match &self.references {
            DocumentReferences::Empty => Vec::new(),
            DocumentReferences::Inline(packed) => packed.materialize(),
            DocumentReferences::LazySmall { .. } | DocumentReferences::LazyLarge { .. } => self
                .full_graph()
                .ok()
                .and_then(|full| {
                    full.packed()
                        .references
                        .inline()
                        .map(PackedReferences::materialize)
                })
                .unwrap_or_default(),
        };
        Document {
            path: self.path.clone(),
            version: self.version(),
            workspace_revision: self.workspace_revision(),
            namespace: self.namespace.name(),
            symbols: (0..self.symbols.len() as u32)
                .map(|index| self.materialize_symbol(index))
                .collect(),
            references,
            call_contracts: self.call_contracts().to_vec(),
            ..Document::default()
        }
    }

    /// Packs a document. `workspace_only` keeps only workspace declaration
    /// kinds and non-variable references (the retained projection).
    pub fn pack(document: &Document, workspace_only: bool) -> PackedDocument {
        let generation = target_generation();
        with_generation(&generation.clone(), || {
            PackedDocument::pack_in(document, workspace_only, None, generation)
        })
    }

    /// Packs a workspace projection in summary form: declaration details are
    /// deferred to `loader` instead of being allocated or interning parameter
    /// names into the global atom table.
    pub fn pack_summary(
        document: &Document,
        loader: Arc<dyn WorkspaceGraphLoader>,
    ) -> PackedDocument {
        let generation = target_generation();
        with_generation(&generation.clone(), || {
            PackedDocument::pack_in(document, true, Some(loader), generation)
        })
    }

    fn pack_in(
        document: &Document,
        workspace_only: bool,
        lazy_loader: Option<Arc<dyn WorkspaceGraphLoader>>,
        generation: Arc<Generation>,
    ) -> PackedDocument {
        let mut builder = PackedBuilder::default();
        let mut any_lazy = false;
        for symbol in &document.symbols {
            if !workspace_only || symbol.kind.is_workspace() {
                if lazy_loader.is_some() {
                    any_lazy |= builder.add_summary(symbol);
                } else {
                    builder.add(symbol);
                }
            }
        }
        let references = if lazy_loader.is_some() {
            let (count, bloom) = ReferenceBloom::from_document(document, workspace_only);
            any_lazy |= count > 0;
            DocumentReferences::lazy(count, bloom)
        } else {
            let filtered: Vec<&Reference> = document
                .references
                .iter()
                .filter(|reference| !workspace_only || reference.kind != NameKind::Variable)
                .collect();
            DocumentReferences::from_packed(PackedReferences::pack(filtered))
        };
        let lazy = lazy_loader.filter(|_| any_lazy).map(LazyDetails::new);
        let workspace_revision = if workspace_only {
            0
        } else {
            document.workspace_revision
        };
        let extras = PackedDocument::extras_from_parts(
            document.version,
            workspace_revision,
            builder.range_extras,
            builder.type_extras,
            clone_call_contracts(&document.call_contracts),
        );
        PackedDocument {
            path: if document.path.is_empty() {
                empty_name()
            } else {
                document.path.clone()
            },
            namespace: Atom::intern(&document.namespace),
            symbols: builder.symbols.into_boxed_slice(),
            extras,
            references,
            lazy,
            generation,
        }
    }

    /// Whether this document's atoms live in `generation`.
    pub(crate) fn is_in(&self, generation: &Generation) -> bool {
        self.generation.same(generation)
    }

    /// A copy of this document whose atoms, interned names, and type names all
    /// live in `generation`, so the old generation can be freed once no
    /// snapshot uses this document any more.
    ///
    /// Caller must run inside `with_generation(generation, ...)`.
    pub(crate) fn rehome_with(
        &self,
        generation: &Arc<Generation>,
        canon: &mut impl crate::canon::CanonSink,
    ) -> PackedDocument {
        let mut document = PackedDocument {
            path: self.path.clone(),
            namespace: self.namespace.in_target(),
            symbols: self.symbols.iter().map(PackedSymbol::rehomed).collect(),
            extras: self.extras.as_deref().map(|extras| {
                Box::new(DocumentExtras {
                    version: extras.version,
                    workspace_revision: extras.workspace_revision,
                    range_extras: extras.range_extras.clone(),
                    type_extras: extras.type_extras.clone(),
                    call_contracts: clone_call_contracts(&extras.call_contracts).into_boxed_slice(),
                })
            }),
            references: self.references.rehomed(),
            lazy: self
                .lazy
                .as_ref()
                .map(|lazy| lazy.rehomed(generation, canon)),
            generation: generation.clone(),
        };
        document.canonicalize(canon);
        document
    }

    /// Visits every type and name retained by this document so a batch
    /// canonicalizer can share equal values across documents.
    pub(crate) fn canonicalize(&mut self, canon: &mut impl crate::canon::CanonSink) {
        self.path = canon.identifier(&self.path);
        for symbol in self.symbols.iter_mut() {
            for slot in &mut symbol.types {
                *slot = canon.ty(slot);
            }
            if let Some(hierarchy) = &mut symbol.hierarchy {
                canon.hierarchy(hierarchy);
            }
            if let Some(detail) = &mut symbol.detail {
                canon.detail(detail);
            }
        }
        if let Some(extras) = &mut self.extras {
            for (_, types) in extras.type_extras.iter_mut() {
                for value in types.iter_mut() {
                    *value = canon.ty(value);
                }
            }
            for contract in extras.call_contracts.iter_mut() {
                canon.call_contract(contract);
            }
        }
        self.references.canonicalize(canon);
    }
}

#[derive(Default)]
pub(crate) struct PackedBuilder {
    pub symbols: Vec<PackedSymbol>,
    pub range_extras: Vec<(u32, [TextRange; 3])>,
    pub type_extras: Vec<(u32, [Type; 4])>,
}

impl PackedBuilder {
    pub fn add(&mut self, source: &Symbol) {
        let detail = symbol_has_detail(source).then(|| {
            Arc::new(SymbolDetail {
                parameters: source
                    .parameters
                    .iter()
                    .map(|parameter| PackedParameter::pack(parameter, &source.id))
                    .collect(),
                method_body_hash: source.method_body_hash,
                signature: source.signature.clone(),
                metadata: source.metadata.clone(),
            })
        });
        self.push_source(source, detail, false);
    }

    /// Packs `source` without allocating or interning its detail payload,
    /// marking it lazy when details exist. Returns whether details exist.
    pub fn add_summary(&mut self, source: &Symbol) -> bool {
        let has_detail = symbol_has_detail(source);
        self.push_source(source, None, has_detail);
        has_detail
    }

    fn push_source(
        &mut self,
        source: &Symbol,
        detail: Option<Arc<SymbolDetail>>,
        lazy_detail: bool,
    ) {
        self.push(PackedCore {
            id: PackedId::new(&source.id, source.kind, &source.fully_qualified),
            name: Atom::intern(&source.name),
            fully_qualified: PackedName::new(
                &source.fully_qualified,
                source.kind,
                &source.name,
                &source.container,
            ),
            container: Atom::intern(&source.container),
            ranges: [source.range, source.selection_range, source.body_range],
            types: [
                source.ty.clone(),
                source.native_type.clone(),
                source.doc_type.clone(),
                source.return_type.clone(),
            ],
            kind: source.kind,
            flags: source.flags,
            visibility: source.visibility,
            write_visibility: source.write_visibility,
            has_write_visibility: source.has_write_visibility,
            hierarchy: source
                .hierarchy
                .get()
                .and_then(PackedHierarchy::from_symbol_hierarchy),
            detail,
            lazy_detail,
        });
    }

    pub fn push(&mut self, core: PackedCore) {
        let index = self.symbols.len() as u32;
        let [range, selection, body] = core.ranges;
        let (start, end) = range_parts(range);
        let mut bits = (core.flags.0 & FLAG_MASK)
            | (core.kind as u32) << KIND_SHIFT
            | (core.visibility as u32) << VISIBILITY_SHIFT
            | (core.write_visibility as u32) << WRITE_VISIBILITY_SHIFT;
        if core.has_write_visibility {
            bits |= HAS_WRITE_VISIBILITY;
        }
        if core.lazy_detail {
            bits |= LAZY_DETAIL;
        }
        debug_assert_eq!(
            core.flags.0
                & !(FLAG_MASK
                    | Flags::INFERRED_RETURN.0
                    | Flags::SOFT_ABSTRACT.0
                    | Flags::EMPTY_BODY.0),
            0,
            "flags exceed packed range"
        );
        let (selection_bits, body_bits) = match (
            compact_subrange(start, selection),
            compact_subrange(start, body),
        ) {
            (Some(selection), Some(body)) => (selection, body),
            _ => {
                bits |= RANGE_EXTRA;
                self.range_extras.push((index, core.ranges));
                (EMPTY_SUBRANGE, EMPTY_SUBRANGE)
            }
        };
        let mut slots = [Type::unknown(), Type::unknown()];
        let mut used = 0usize;
        let mut overflow = false;
        let mut selectors = [TYPE_UNKNOWN; 4];
        for (field, value) in core.types.iter().enumerate() {
            if value.is_unknown() {
                continue;
            }
            if let Some(slot) = slots[..used].iter().position(|slot| slot == value) {
                selectors[field] = if slot == 0 { TYPE_SLOT0 } else { TYPE_SLOT1 };
            } else if used < 2 {
                slots[used] = value.clone();
                selectors[field] = if used == 0 { TYPE_SLOT0 } else { TYPE_SLOT1 };
                used += 1;
            } else {
                overflow = true;
            }
        }
        if overflow {
            selectors = [TYPE_EXTRA; 4];
            slots = [Type::unknown(), Type::unknown()];
            self.type_extras.push((index, core.types));
        }
        for (field, selector) in selectors.iter().enumerate() {
            bits |= selector << (SELECTOR_SHIFT + 2 * field as u32);
        }
        let (id, mut derived) = match core.id {
            PackedId::Derived => (0, DERIVED_ID),
            PackedId::Stored(atom) => (atom.raw(), 0),
        };
        let fully_qualified = match core.fully_qualified {
            PackedName::Stored(atom) => atom,
            PackedName::Member(owner) => {
                derived |= MEMBER_NAME;
                owner
            }
        };
        if core.flags.has(Flags::INFERRED_RETURN) {
            derived |= INFERRED_RETURN;
        }
        if core.flags.has(Flags::SOFT_ABSTRACT) {
            derived |= SOFT_ABSTRACT;
        }
        if core.flags.has(Flags::EMPTY_BODY) {
            derived |= EMPTY_BODY;
        }
        self.symbols.push(PackedSymbol {
            id: AtomicU32::new(id),
            name: core.name,
            fully_qualified,
            container: core.container,
            start,
            end,
            selection: selection_bits,
            body: body_bits,
            types: slots,
            hierarchy: core.hierarchy,
            detail: core.detail,
            bits,
            derived,
        });
    }
}

pub(crate) fn symbol_has_detail(source: &Symbol) -> bool {
    !source.parameters.is_empty()
        || source.method_body_hash != 0
        || source.signature.get().is_some()
        || source.metadata.get().is_some()
}

/// Unpacked core fields of one symbol, used by the packer and the decoder.
pub(crate) struct PackedCore {
    pub id: PackedId,
    pub name: Atom,
    pub fully_qualified: PackedName,
    pub container: Atom,
    pub ranges: [TextRange; 3],
    pub types: [Type; 4],
    pub kind: SymbolKind,
    pub flags: Flags,
    pub visibility: Visibility,
    pub write_visibility: Visibility,
    pub has_write_visibility: bool,
    pub hierarchy: Option<Box<PackedHierarchy>>,
    pub detail: Option<Arc<SymbolDetail>>,
    pub lazy_detail: bool,
}

/// Which declared type is the effective parameter type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum ParameterTypeSource {
    #[default]
    Native = 0,
    Doc,
    Explicit,
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct PackedParameter {
    pub name: Atom,
    pub native_type: Type,
    pub doc_type: Type,
    start: u32,
    end: u32,
    /// Selection and default ranges relative to `start`; exact values live
    /// in `extras.ranges` when they do not fit.
    selection: u32,
    default: u32,
    pub extras: Option<Box<ParameterExtras>>,
    pub flags: u16,
    pub source: ParameterTypeSource,
    pub optional: bool,
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct ParameterExtras {
    /// An explicit ID that differs from the one derived from the owner.
    pub id: Option<SymbolId>,
    /// Exact `[range, selection, default]` when the compact form cannot
    /// represent them.
    pub ranges: Option<[TextRange; 3]>,
    pub ty: Type,
    pub assistant_tags: Vec<Str>,
    pub attributes: Vec<Attribute>,
    pub default_value: Option<Box<AttributeValue>>,
}

impl ParameterExtras {
    fn is_empty(&self) -> bool {
        self.id.is_none()
            && self.ranges.is_none()
            && self.ty.is_unknown()
            && self.assistant_tags.is_empty()
            && self.attributes.is_empty()
            && self.default_value.is_none()
    }
}

/// The parameter ID derived from its owner, matching what the binder
/// produces through [`crate::new_symbol_id`].
pub(crate) fn derived_parameter_id(owner: &str, name: &str) -> String {
    let mut id = String::with_capacity(3 + owner.len() + name.len());
    id.push_str("9:");
    write_lower_identifier(&mut id, owner);
    id.push(':');
    write_lower_identifier(&mut id, name);
    id
}

impl PackedParameter {
    pub fn pack(source: &Parameter, owner: &str) -> PackedParameter {
        let mut extras = ParameterExtras::default();
        let source_kind = if source.ty == source.native_type {
            ParameterTypeSource::Native
        } else if source.ty == source.doc_type {
            ParameterTypeSource::Doc
        } else {
            extras.ty = source.ty.clone();
            ParameterTypeSource::Explicit
        };
        // An empty ID is replaced by the derived one; only IDs
        // that differ from the derivation are stored.
        if !source.id.is_empty()
            && (owner.is_empty()
                || source.name.is_empty()
                || *source.id != derived_parameter_id(owner, &source.name))
        {
            extras.id = Some(source.id.clone());
        }
        extras.assistant_tags = source.assistant_tags.clone();
        extras.attributes = source.attributes.clone();
        extras.default_value = source.default_value.clone();
        PackedParameter::new(
            Atom::intern(&source.name),
            source.native_type.clone(),
            source.doc_type.clone(),
            [source.range, source.selection_range, source.default_range],
            extras,
            source.flags.0 as u16,
            source_kind,
            source.optional,
        )
    }

    /// Builds a parameter, moving ranges that do not fit the compact form
    /// into `extras`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        name: Atom,
        native_type: Type,
        doc_type: Type,
        ranges: [TextRange; 3],
        mut extras: ParameterExtras,
        flags: u16,
        source: ParameterTypeSource,
        optional: bool,
    ) -> PackedParameter {
        let (start, end) = range_parts(ranges[0]);
        let (selection, default) = match (
            compact_subrange(start, ranges[1]),
            compact_subrange(start, ranges[2]),
        ) {
            (Some(selection), Some(default)) => (selection, default),
            _ => {
                extras.ranges = Some(ranges);
                (EMPTY_SUBRANGE, EMPTY_SUBRANGE)
            }
        };
        PackedParameter {
            name,
            native_type,
            doc_type,
            start,
            end,
            selection,
            default,
            extras: (!extras.is_empty()).then(|| Box::new(extras)),
            flags,
            source,
            optional,
        }
    }

    /// `[range, selection range, default range]`.
    pub fn ranges(&self) -> [TextRange; 3] {
        if let Some(ranges) = self.extras.as_ref().and_then(|extras| extras.ranges) {
            return ranges;
        }
        [
            text_range(self.start, self.end),
            expand_subrange(self.start, self.selection),
            expand_subrange(self.start, self.default),
        ]
    }

    pub fn effective_type(&self) -> Type {
        match self.source {
            ParameterTypeSource::Native => self.native_type.clone(),
            ParameterTypeSource::Doc => self.doc_type.clone(),
            ParameterTypeSource::Explicit => self
                .extras
                .as_ref()
                .map(|extras| extras.ty.clone())
                .unwrap_or_default(),
        }
    }

    pub fn id(&self, owner: &str) -> SymbolId {
        if let Some(id) = self.extras.as_ref().and_then(|extras| extras.id.as_ref()) {
            return id.clone();
        }
        if owner.is_empty() || self.name.is_empty() {
            return SymbolId::default();
        }
        SymbolId::from(derived_parameter_id(owner, self.name.as_str()))
    }

    pub fn materialize(&self, owner: &str) -> Parameter {
        let extras = self.extras.as_deref();
        let [range, selection_range, default_range] = self.ranges();
        Parameter {
            id: self.id(owner),
            name: self.name.name(),
            ty: self.effective_type(),
            native_type: self.native_type.clone(),
            doc_type: self.doc_type.clone(),
            assistant_tags: extras
                .map(|extras| extras.assistant_tags.clone())
                .unwrap_or_default(),
            attributes: extras
                .map(|extras| extras.attributes.clone())
                .unwrap_or_default(),
            default_value: extras.and_then(|extras| extras.default_value.clone()),
            range,
            selection_range,
            default_range,
            flags: Flags(u32::from(self.flags)),
            optional: self.optional,
        }
    }
}
