//! Batch-scoped and concurrent canonicalization of retained graph values.
//!
//! Identifier-like strings (class, member, parameter, and template names) and
//! every [`swlsp_php_types::Name`] inside retained [`Type`]s are shared through
//! the current [`crate::atom`] generation. Free text (summaries, attribute
//! expressions, literal values) is deduplicated only within the batch so that
//! discarded documents release it. Types are deduplicated structurally
//! bottom-up, so equal types and shared inner nodes across documents share one
//! immutable `Arc<Node>`.

use std::hash::BuildHasher;
use std::sync::{Arc, Mutex};

use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};
use swlsp_php_types::Type;

use crate::atom::{hash_str, intern_str};
use crate::call_contract::{CallContract, CallValue, ExpectedArgumentContract};
use crate::codec::DecodeError;
use crate::packed::{PackedHierarchy, SymbolDetail};
use crate::str::Str;
use crate::symbol::{Attribute, AttributeValue, Shared, SignatureExtras, SymbolId, SymbolMetadata};

const TYPE_SHARDS: usize = 16;

/// Single-threaded or sharded-concurrent canonicalization sink shared by
/// [`Canon`] and [`LocalSharedCanon`].
pub(crate) trait CanonSink {
    fn identifier(&mut self, value: &Str) -> Str {
        if value.is_empty() {
            Str::EMPTY
        } else {
            intern_str(value)
        }
    }

    fn text(&mut self, value: &Str) -> Str;

    fn text_str(&mut self, value: &str) -> Str;

    fn ty(&mut self, value: &Type) -> Type;

    fn types(&mut self, values: &mut [Type]) {
        for value in values {
            *value = self.ty(value);
        }
    }

    fn identifiers(&mut self, values: &mut [Str]) {
        for value in values {
            *value = self.identifier(value);
        }
    }

    fn hierarchy(&mut self, hierarchy: &mut PackedHierarchy) {
        match hierarchy {
            PackedHierarchy::SingleExtends(name)
            | PackedHierarchy::SingleImplements(name)
            | PackedHierarchy::SingleTrait(name) => {
                *name = self.identifier(name);
            }
            PackedHierarchy::Full { names, extras, .. } => {
                self.identifiers(names);
                if let Some(extras) = extras {
                    self.types(&mut extras.extends_types);
                    self.types(&mut extras.implements_types);
                    self.types(&mut extras.trait_types);
                    for alias in extras.aliases.iter_mut() {
                        alias.trait_name = self.identifier(&alias.trait_name);
                        alias.method = self.identifier(&alias.method);
                        alias.alias = self.identifier(&alias.alias);
                    }
                }
            }
        }
    }

    fn detail(&mut self, detail: &mut Arc<SymbolDetail>) {
        let source: &SymbolDetail = detail;
        let mut parameters = Vec::with_capacity(source.parameters.len());
        for parameter in source.parameters.iter() {
            let extras = parameter
                .extras
                .as_ref()
                .map(|extras| crate::packed::ParameterExtras {
                    id: extras
                        .id
                        .as_ref()
                        .map(|id| SymbolId::new(self.identifier(id.name()))),
                    ranges: None,
                    ty: extras.ty.clone(),
                    assistant_tags: extras.assistant_tags.clone(),
                    attributes: extras.attributes.clone(),
                    default_value: extras.default_value.clone(),
                });
            let mut parameter = crate::packed::PackedParameter::new(
                parameter.name.in_target(),
                self.ty(&parameter.native_type),
                self.ty(&parameter.doc_type),
                parameter.ranges(),
                extras.unwrap_or_default(),
                parameter.flags,
                parameter.source,
                parameter.optional,
            );
            if let Some(extras) = &mut parameter.extras {
                extras.ty = self.ty(&extras.ty);
                self.identifiers(&mut extras.assistant_tags);
                self.attributes(&mut extras.attributes);
                if let Some(value) = &mut extras.default_value {
                    self.attribute_value(value);
                }
            }
            parameters.push(parameter);
        }
        let signature = source.signature.get().map(|signature| {
            let mut value = SignatureExtras::clone(signature);
            for template in &mut value.templates {
                template.name = self.identifier(&template.name);
                template.bound = self.ty(&template.bound);
                template.default = self.ty(&template.default);
            }
            self.types(&mut value.throws);
            for assertion in &mut value.assertions {
                assertion.target = self.identifier(&assertion.target);
                assertion.ty = self.ty(&assertion.ty);
            }
            for literal in &mut value.literal_returns {
                literal.value = self.text(&literal.value);
                literal.ty = self.ty(&literal.ty);
            }
            for constant in &mut value.constant_returns {
                constant.receiver = self.identifier(&constant.receiver);
                constant.name = self.identifier(&constant.name);
            }
            for constant in &mut value.documented_constants {
                constant.receiver = self.identifier(&constant.receiver);
                constant.name = self.identifier(&constant.name);
            }
            Arc::new(value)
        });
        let metadata = source.metadata.get().map(|metadata| {
            let mut value = SymbolMetadata::clone(metadata);
            self.attributes(&mut value.attributes);
            for item in &mut value.constant_array {
                item.key = self.text(&item.key);
                item.value = self.text(&item.value);
                item.ty = self.ty(&item.ty);
            }
            if let Some(backing) = &mut value.enum_backing {
                **backing = self.ty(backing);
            }
            Arc::new(value)
        });
        *detail = Arc::new(SymbolDetail {
            method_body_hash: source.method_body_hash,
            parameters: parameters.into_boxed_slice(),
            signature: Shared::from_arc(signature),
            metadata: Shared::from_arc(metadata),
        });
    }

    fn attributes(&mut self, attributes: &mut [Attribute]) {
        for attribute in attributes {
            attribute.name = self.identifier(&attribute.name);
            for argument in &mut attribute.arguments {
                argument.name = self.identifier(&argument.name);
                self.attribute_value(&mut argument.value);
            }
        }
    }

    fn attribute_value(&mut self, value: &mut AttributeValue) {
        value.value = self.text(&value.value);
        value.expression = self.text(&value.expression);
        for item in &mut value.items {
            self.attribute_value(&mut item.key);
            self.attribute_value(&mut item.value);
        }
    }

    fn call_contract(&mut self, contract: &mut CallContract) {
        contract.target.name = self.identifier(&contract.target.name);
        contract.target.class = self.identifier(&contract.target.class);
        for entry in &mut contract.return_contract.map {
            self.call_value(&mut entry.key);
            self.call_value(&mut entry.result);
        }
        self.expected(&mut contract.expected_arguments);
        for value in &mut contract.expected_return_values {
            self.call_value(value);
        }
        self.expected(&mut contract.exit_arguments);
    }

    fn expected(&mut self, contracts: &mut [ExpectedArgumentContract]) {
        for contract in contracts {
            for value in &mut contract.values {
                self.call_value(value);
            }
        }
    }

    fn call_value(&mut self, value: &mut CallValue) {
        value.value = self.text(&value.value);
        value.expression = self.text(&value.expression);
    }
}

#[derive(Default)]
pub(crate) struct Canon {
    types: FxHashSet<Type>,
    text: FxHashSet<Str>,
}

impl Canon {
    pub fn with_capacity(types: usize) -> Self {
        let mut canon = Canon::default();
        canon.types.reserve(types);
        canon
    }
}

impl CanonSink for Canon {
    fn text(&mut self, value: &Str) -> Str {
        if value.is_empty() || value.is_static() {
            return value.clone();
        }
        if let Some(existing) = self.text.get(value.as_str()) {
            return existing.clone();
        }
        // Detach interned free text so old atom generations are not pinned.
        let owned = if value.is_interned() {
            Str::from(value.as_str())
        } else {
            value.clone()
        };
        self.text.insert(owned.clone());
        owned
    }

    fn text_str(&mut self, value: &str) -> Str {
        if value.is_empty() {
            return Str::EMPTY;
        }
        if let Some(existing) = self.text.get(value) {
            return existing.clone();
        }
        let owned = Str::from(value);
        self.text.insert(owned.clone());
        owned
    }

    fn ty(&mut self, value: &Type) -> Type {
        if value.is_inline() {
            return value.clone();
        }
        if let Some(existing) = self.types.get(value) {
            return existing.clone();
        }
        let canonical = value.canonicalize_node_with(&mut intern_str, &mut |child| self.ty(child));
        if let Some(existing) = self.types.get(&canonical) {
            return existing.clone();
        }
        self.types.insert(canonical.clone());
        canonical
    }
}

/// Sharded concurrent type and text canonicalizer shared across parallel
/// restore workers so decoded and packed documents are already canonical when
/// workers join, avoiding a serial post-pass.
pub(crate) struct SharedTypeCanon {
    types: [Mutex<FxHashSet<Type>>; TYPE_SHARDS],
    parsed: [Mutex<FxHashMap<Box<str>, Type>>; TYPE_SHARDS],
    text: [Mutex<FxHashSet<Str>>; TYPE_SHARDS],
}

impl SharedTypeCanon {
    pub fn with_capacity(expected_types: usize) -> Self {
        let per_shard = expected_types / TYPE_SHARDS;
        Self {
            types: std::array::from_fn(|_| {
                let mut set = FxHashSet::default();
                set.reserve(per_shard);
                Mutex::new(set)
            }),
            parsed: std::array::from_fn(|_| {
                let mut map = FxHashMap::default();
                map.reserve(per_shard);
                Mutex::new(map)
            }),
            text: std::array::from_fn(|_| Mutex::new(FxHashSet::default())),
        }
    }

    fn type_shard(value: &Type) -> usize {
        ((FxBuildHasher.hash_one(value) >> 32) as usize) & (TYPE_SHARDS - 1)
    }

    fn str_shard(value: &str) -> usize {
        ((hash_str(value) >> 32) as usize) & (TYPE_SHARDS - 1)
    }

    /// Canonicalizes `value` bottom-up into the shared type shards, interning
    /// every name into the pinned atom generation. Never holds a shard lock
    /// across recursion.
    pub fn ty(&self, value: &Type) -> Type {
        if value.is_inline() {
            return value.clone();
        }
        let shard_index = Self::type_shard(value);
        {
            let shard = self.types[shard_index]
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if let Some(existing) = shard.get(value) {
                return existing.clone();
            }
        }
        let canonical = value.canonicalize_node_with(&mut intern_str, &mut |child| self.ty(child));
        let mut shard = self.types[shard_index]
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(existing) = shard.get(&canonical) {
            return existing.clone();
        }
        shard.insert(canonical.clone());
        canonical
    }

    /// Parses and canonicalizes a persisted type string, reusing any prior
    /// worker's result for the same text.
    pub fn parse_persisted(&self, text: &str) -> Result<Type, DecodeError> {
        let shard_index = Self::str_shard(text);
        {
            let shard = self.parsed[shard_index]
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if let Some(existing) = shard.get(text) {
                return Ok(existing.clone());
            }
        }
        let parsed = swlsp_php_types::parse_persisted(text)
            .map_err(|parse| DecodeError(format!("parse persisted PHP type {text:?}: {parse}")))?;
        let canonical = self.ty(&parsed);
        let mut shard = self.parsed[shard_index]
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        Ok(shard
            .entry(text.into())
            .or_insert_with(|| canonical.clone())
            .clone())
    }

    pub fn text(&self, value: &Str) -> Str {
        if value.is_empty() || value.is_static() {
            return value.clone();
        }
        let shard_index = Self::str_shard(value.as_str());
        let mut shard = self.text[shard_index]
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(existing) = shard.get(value.as_str()) {
            return existing.clone();
        }
        let owned = if value.is_interned() {
            Str::from(value.as_str())
        } else {
            value.clone()
        };
        shard.insert(owned.clone());
        owned
    }

    pub fn text_str(&self, value: &str) -> Str {
        if value.is_empty() {
            return Str::EMPTY;
        }
        let shard_index = Self::str_shard(value);
        let mut shard = self.text[shard_index]
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(existing) = shard.get(value) {
            return existing.clone();
        }
        let owned = Str::from(value);
        shard.insert(owned.clone());
        owned
    }
}

/// Per-worker L1 cache in front of [`SharedTypeCanon`] so hot types avoid
/// touching shard mutexes while packing stub documents or canonicalizing
/// graphs in parallel.
pub(crate) struct LocalSharedCanon<'a> {
    shared: &'a SharedTypeCanon,
    types: FxHashSet<Type>,
}

impl<'a> LocalSharedCanon<'a> {
    pub fn new(shared: &'a SharedTypeCanon) -> Self {
        Self {
            shared,
            types: FxHashSet::default(),
        }
    }
}

impl CanonSink for LocalSharedCanon<'_> {
    fn text(&mut self, value: &Str) -> Str {
        self.shared.text(value)
    }

    fn text_str(&mut self, value: &str) -> Str {
        self.shared.text_str(value)
    }

    fn ty(&mut self, value: &Type) -> Type {
        if value.is_inline() {
            return value.clone();
        }
        if let Some(existing) = self.types.get(value) {
            return existing.clone();
        }
        let canonical = self.shared.ty(value);
        self.types.insert(canonical.clone());
        canonical
    }
}
