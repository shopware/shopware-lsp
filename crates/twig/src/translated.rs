//! Resolve DAL entities by name and project translated fields onto
//! `entity.translated`. Only the latter needs a reverse index by PHP class.
use crate::php_access::first_twig_child;
use crate::{PhpAccessResolver, accessor_member_name_node};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use swlsp_parser_twig::syntax::*;
use swlsp_php_types::{Kind, ShapeField, Type};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt as _, TextRange};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslatedField {
    pub name: String,
    pub path: String,
    pub range: TextRange,
}

/// Classes supplied by the indexed definition of a DAL entity.
pub struct EntityClasses {
    pub entity: String,
    pub collection: String,
}

/// Supplies DAL facts without coupling Twig to Shopware's index crate.
pub trait DalProvider: Send + Sync {
    fn revision(&self) -> u64;
    fn entity_classes(&self, name: &str) -> Option<EntityClasses>;
    fn translated_fields_by_entity_class(&self) -> Option<BTreeMap<String, Vec<TranslatedField>>>;
}

fn sort_fields(values: &mut Vec<TranslatedField>) {
    values.sort_by(|a, b| {
        (&a.name, &a.path, a.range.start(), a.range.end()).cmp(&(
            &b.name,
            &b.path,
            b.range.start(),
            b.range.end(),
        ))
    });
    values.dedup_by(|a, b| a.name == b.name && a.path == b.path && a.range == b.range);
}

type Fields = BTreeMap<String, Vec<TranslatedField>>;
pub(crate) struct DalTypes {
    provider: Arc<dyn DalProvider>,
    cache: Mutex<Option<(u64, Arc<Fields>)>>,
}
impl DalTypes {
    pub(crate) fn new(provider: Arc<dyn DalProvider>) -> Self {
        Self {
            provider,
            cache: Mutex::default(),
        }
    }
    pub(crate) fn revision(&self) -> u64 {
        self.provider.revision()
    }
    pub(crate) fn entity_classes(&self, name: &str) -> Option<EntityClasses> {
        self.provider.entity_classes(name)
    }
    fn fields(&self) -> Option<Arc<Fields>> {
        let mut cache = self.cache.lock().ok()?;
        let revision = self.revision();
        if let Some((cached, fields)) = &*cache
            && *cached == revision
        {
            return Some(fields.clone());
        }
        let mut fields = self.provider.translated_fields_by_entity_class()?;
        for values in fields.values_mut() {
            sort_fields(values);
        }
        let fields = Arc::new(fields);
        *cache = Some((revision, fields.clone()));
        Some(fields)
    }
}

impl PhpAccessResolver<'_> {
    fn translated_for(&self, ty: &Type) -> Option<Vec<TranslatedField>> {
        if !matches!(ty.kind(), Kind::Object | Kind::Union) {
            return None;
        }
        let fields = self.twig?.dal()?.fields()?;
        let mut classes = Vec::new();
        for member in if ty.kind() == Kind::Union {
            ty.arguments()
        } else {
            std::slice::from_ref(ty)
        } {
            if member.kind() == Kind::Null {
                continue;
            }
            if member.kind() != Kind::Object {
                return None;
            }
            let name = member.name().trim_start_matches('\\');
            if let Some(found) = fields.get(name) {
                classes.push(found);
                continue;
            }
            let mut parents = self.snapshot().classes(name);
            let mut seen = std::collections::HashSet::new();
            let mut inherited = None;
            while let Some(parent) = parents.pop() {
                if !seen.insert(parent.id.clone()) {
                    continue;
                }
                if let Some(found) = fields.get(parent.fully_qualified.trim_start_matches('\\')) {
                    inherited = Some(found);
                    break;
                }
                parents.extend(self.snapshot().direct_supertypes(parent.id.as_str()));
            }
            classes.push(inherited?);
        }
        if classes.is_empty() {
            return None;
        }
        if let [fields] = classes.as_slice() {
            return Some((*fields).clone());
        }
        // Distinct PHP types can share one inherited DAL definition.
        let mut result = classes.into_iter().flatten().cloned().collect();
        sort_fields(&mut result);
        Some(result)
    }

    pub(crate) fn translated_shape(&self, receiver: &Type) -> Option<Type> {
        let fields = self.translated_for(receiver)?;
        let mut keys = BTreeMap::new();
        for field in fields {
            keys.entry(field.name.clone()).or_insert_with(|| {
                let ty = self.cached_php_member_type(receiver, &field.name);
                ShapeField::new(
                    &field.name,
                    if ty.is_unknown() { Type::mixed() } else { ty },
                )
            });
        }
        Some(Type::array_shape(keys.into_values().collect(), true))
    }

    /// Only a direct access through an entity's translated map carries DAL locations.
    pub fn translated_fields(
        &self,
        path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
    ) -> Option<Vec<TranslatedField>> {
        let inner = accessor
            .children()
            .find(|n| n.kind() == TWIG_OPERAND)
            .and_then(|n| first_twig_child(&n))?;
        if inner.kind() != TWIG_ACCESSOR
            || accessor_member_name_node(&inner)?.text_string().trim() != "translated"
        {
            return None;
        }
        let receiver = self.accessor_receiver_type(path, root, &inner);
        self.translated_for(&receiver)
    }
}
