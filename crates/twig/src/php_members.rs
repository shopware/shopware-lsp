//! Raw Twig attribute lookups depend only on the PHP snapshot, receiver
//! (including its generic arguments) and exact spelling of the attribute.
use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock, Weak};

use swlsp_php_resolver::ResolvedMember;
use swlsp_php_semantic::Snapshot;
use swlsp_php_types::Type;

use crate::php_access::{PhpAccessResolver, member_type, resolve_php_members};

/// Limit retained symbols and misses from partially typed names.
const MAX_LOOKUPS: usize = 4096;

#[derive(PartialEq, Eq, Hash)]
struct Key(Type, String);

trait KeyView {
    fn ty(&self) -> &Type;
    fn name(&self) -> &str;
}

impl KeyView for Key {
    fn ty(&self) -> &Type {
        &self.0
    }

    fn name(&self) -> &str {
        &self.1
    }
}

impl KeyView for (&Type, &str) {
    fn ty(&self) -> &Type {
        self.0
    }

    fn name(&self) -> &str {
        self.1
    }
}

impl<'a> Borrow<dyn KeyView + 'a> for Key {
    fn borrow(&self) -> &(dyn KeyView + 'a) {
        self
    }
}

impl PartialEq for dyn KeyView + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.ty() == other.ty() && self.name() == other.name()
    }
}

impl Eq for dyn KeyView + '_ {}

impl Hash for dyn KeyView + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.ty().hash(state);
        self.name().hash(state);
    }
}

#[derive(Default)]
pub(crate) struct MemberCache {
    snapshot: Weak<Snapshot>,
    entries: HashMap<Key, Arc<Lookup>>,
}

pub(crate) struct Lookup {
    pub members: Vec<ResolvedMember>,
    ty: OnceLock<Type>,
}

impl PhpAccessResolver<'_> {
    pub(crate) fn php_members(&self, receiver: &Type, name: &str) -> Arc<Lookup> {
        let snapshot = self.snapshot();
        let probe = (receiver, name);
        if let Ok(cache) = self.member_cache.read()
            && cache.snapshot.as_ptr() == Arc::as_ptr(snapshot)
            && let Some(lookup) = cache.entries.get(&probe as &dyn KeyView)
        {
            return lookup.clone();
        }
        // PHP resolution may trigger return inference. Never hold the lock
        // through that work or publish a call-specific repository result.
        let lookup = Arc::new(Lookup {
            members: resolve_php_members(snapshot, receiver, name),
            ty: OnceLock::new(),
        });
        if let Ok(mut cache) = self.member_cache.write() {
            if cache.snapshot.as_ptr() != Arc::as_ptr(snapshot)
                || cache.entries.len() >= MAX_LOOKUPS
            {
                cache.entries.clear();
                cache.snapshot = Arc::downgrade(snapshot);
            }
            cache
                .entries
                .insert(Key(receiver.clone(), name.to_owned()), lookup.clone());
        }
        lookup
    }

    pub(crate) fn cached_php_member_type(&self, receiver: &Type, name: &str) -> Type {
        if receiver.is_unknown() || name.is_empty() {
            return Type::unknown();
        }
        let lookup = self.php_members(receiver, name);
        lookup
            .ty
            .get_or_init(|| member_type(self.snapshot(), receiver, &lookup.members))
            .clone()
    }
}
