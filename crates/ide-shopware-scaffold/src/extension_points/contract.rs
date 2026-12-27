//! The type a decorator of a service implements.

use swlsp_php_resolver::MemberResolver;
use swlsp_php_semantic::{Flags, Snapshot, Symbol, SymbolKind, SymbolView, Visibility};
use swlsp_textutil::{eq_ignore_case, lowercase};

pub(crate) const GET_DECORATED: &str = "getDecorated";
const BECOMES_ABSTRACT: &str = "Shopware\\Core\\Framework\\Deprecation\\BCChange\\BecomesAbstract";

/// The abstract class or interface the users of `class` accept instead of
/// it: the nearest abstract class that declares `getDecorated()`, otherwise
/// the interface of the same vendor. `None` when there is none, when several
/// interfaces qualify, or when a decorator cannot implement it.
pub(super) fn contract_of(snapshot: &Snapshot, class: &str) -> Option<Symbol> {
    let view = snapshot.class_views(class).into_iter().next()?;
    let resolver = MemberResolver::new(snapshot);
    let hierarchy = resolver.hierarchy_views(view);
    let mut abstract_classes: Vec<SymbolView<'_>> = hierarchy
        .iter()
        .copied()
        .filter(|owner| {
            owner.kind() == SymbolKind::Class
                && owner.flags().has(Flags::ABSTRACT)
                && !snapshot.member_views(owner.id(), GET_DECORATED).is_empty()
        })
        .collect();
    // The nearest one is a subtype of all others.
    abstract_classes.sort_by_key(|owner| std::cmp::Reverse(resolver.hierarchy_views(*owner).len()));
    let contract = match abstract_classes.first() {
        Some(contract) => *contract,
        None => vendor_interface(&hierarchy, view)?,
    };
    let contract = contract.materialize_stored();
    let internal = contract.flags.has(Flags::INTERNAL);
    (!internal && delegated_methods(snapshot, &contract.fully_qualified).is_some())
        .then_some(contract)
}

fn vendor_interface<'a>(
    hierarchy: &[SymbolView<'a>],
    class: SymbolView<'a>,
) -> Option<SymbolView<'a>> {
    if class.kind() == SymbolKind::Interface {
        return Some(class);
    }
    let vendor = vendor(class.fully_qualified());
    let mut interfaces: Vec<SymbolView<'a>> = hierarchy
        .iter()
        .copied()
        .filter(|owner| {
            owner.kind() == SymbolKind::Interface
                && !vendor.is_empty()
                && eq_ignore_case(self::vendor(owner.fully_qualified()), vendor)
        })
        .collect();
    let named = format!("{}Interface", class.name());
    if let Some(interface) = interfaces
        .iter()
        .find(|interface| eq_ignore_case(interface.name(), &named))
    {
        return Some(*interface);
    }
    (interfaces.len() == 1).then(|| interfaces.remove(0))
}

/// The first segment of a namespace.
pub(crate) fn vendor(class: &str) -> &str {
    let class = class.trim_start_matches('\\');
    class.split_once('\\').map_or("", |(vendor, _)| vendor)
}

/// The methods a decorator of `contract` hands on to the service it wraps,
/// by name. `None` when it cannot: a required method is static or not
/// public, or there is none. Nobody calls `getDecorated()` from outside, so
/// it may be protected.
pub(crate) fn delegated_methods(snapshot: &Snapshot, contract: &str) -> Option<Vec<Symbol>> {
    let view = snapshot.class_views(contract).into_iter().next()?;
    let resolver = MemberResolver::new(snapshot);
    let hierarchy = resolver.hierarchy_views(view);
    let mut names: Vec<String> = hierarchy
        .iter()
        .flat_map(|owner| snapshot.member_views_of(owner.id()))
        .filter(|member| {
            member.kind() == SymbolKind::Method && !member.flags().has(Flags::SYNTHETIC)
        })
        .map(|member| lowercase(member.name()))
        .collect();
    names.sort();
    names.dedup();
    let mut methods = Vec::new();
    for name in names {
        let declarations = resolver.method_declarations_in(&hierarchy, &name);
        let open = |member: &SymbolView<'_>| {
            let declared_by = snapshot.symbol_view(member.container());
            member.flags().has(Flags::ABSTRACT)
                || member.flags().has(Flags::SOFT_ABSTRACT)
                || declared_by.is_some_and(|owner| owner.kind() == SymbolKind::Interface)
        };
        let nearest = declarations
            .iter()
            .find(|member| member.container() == view.id())
            .or(declarations.first())?;
        let method = nearest.materialize_stored();
        // A method the contract implements itself needs no copy, unless
        // Shopware announced that it will not implement it any longer.
        let announced = method
            .attributes()
            .iter()
            .any(|attribute| eq_ignore_case(&attribute.name, BECOMES_ABSTRACT));
        if !announced && !declarations.iter().all(open) {
            continue;
        }
        let callable = match nearest.visibility() {
            Visibility::Public => true,
            Visibility::Protected => eq_ignore_case(&name, GET_DECORATED),
            Visibility::Private => false,
        };
        if !callable || nearest.flags().has(Flags::STATIC) {
            return None;
        }
        methods.push(method);
    }
    if methods.is_empty() {
        return None;
    }
    // In the order of the source, `getDecorated()` first.
    methods.sort_by_key(|method| {
        (
            !eq_ignore_case(&method.name, GET_DECORATED),
            method.path.clone(),
            method.range.start(),
        )
    });
    Some(methods)
}
