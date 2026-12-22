//! Object creation references the class. Map that reference to the effective
//! constructor, and reverse the mapping for incoming calls.

use std::collections::BTreeSet;
use swlsp_lsp::{Context, ProviderResult};
use swlsp_php_resolver::MemberResolver;
use swlsp_php_semantic::{Snapshot, Symbol, SymbolId, SymbolKind};
use swlsp_php_types::Type;

fn constructors(snapshot: &Snapshot, class: &Symbol) -> Vec<SymbolId> {
    MemberResolver::new(snapshot).method_ids(
        &Type::named(&class.fully_qualified, Vec::new()),
        "__construct",
    )
}

pub(super) fn targets(snapshot: &Snapshot, symbols: Vec<Symbol>) -> Vec<Symbol> {
    let mut seen = BTreeSet::new();
    symbols
        .into_iter()
        .filter(|s| s.is_class_like())
        .flat_map(|s| constructors(snapshot, &s))
        .filter(|id| seen.insert(id.clone()))
        .filter_map(|id| snapshot.symbol(&id))
        .collect()
}

pub(super) fn class_ids(
    ctx: &Context,
    snapshot: &Snapshot,
    target: &Symbol,
) -> ProviderResult<BTreeSet<SymbolId>> {
    let mut ids = BTreeSet::new();
    if target.kind != SymbolKind::Method || !target.name.eq_ignore_ascii_case("__construct") {
        return Ok(ids);
    }
    let mut pending: Vec<_> = snapshot.symbol(&target.container).into_iter().collect();
    let mut seen = BTreeSet::new();
    while let Some(class) = pending.pop() {
        ctx.check()?;
        if !seen.insert(class.id.clone()) {
            continue;
        }
        if class.kind == SymbolKind::Trait {
            pending.extend(snapshot.trait_consumers(&class.fully_qualified));
            continue;
        }
        if constructors(snapshot, &class).contains(&target.id) {
            ids.insert(class.id.clone());
            pending.extend(snapshot.direct_subtypes(&class.fully_qualified));
            pending.extend(snapshot.class_aliases(&class.fully_qualified));
        }
    }
    Ok(ids)
}
