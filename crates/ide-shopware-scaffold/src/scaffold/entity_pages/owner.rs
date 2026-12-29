//! Which customer a record belongs to, when it belongs to one.

use swlsp_shopware_entityschema::{
    EntitySpec, FIELD_FOREIGN_KEY, FIELD_MANY_TO_ONE, FIELD_ONE_TO_ONE, FieldSpec,
};

/// Entities of Shopware that lead to a customer, with the rest of the path.
const LEADING: [(&str, &str); 4] = [
    (
        "Shopware\\Core\\Checkout\\Order\\OrderDefinition",
        "orderCustomer.customerId",
    ),
    (
        "Shopware\\Core\\Checkout\\Order\\Aggregate\\OrderLineItem\\OrderLineItemDefinition",
        "order.orderCustomer.customerId",
    ),
    (
        "Shopware\\Core\\Checkout\\Order\\Aggregate\\OrderCustomer\\OrderCustomerDefinition",
        "customerId",
    ),
    (
        "Shopware\\Core\\Checkout\\Customer\\Aggregate\\CustomerAddress\\CustomerAddressDefinition",
        "customerId",
    ),
];
const CUSTOMER: &str = "Shopware\\Core\\Checkout\\Customer\\CustomerDefinition";

/// How far a record may be from its customer.
const DEPTH: usize = 4;

/// The path from a record of `spec` to the ID of its customer, such as
/// `customerId` or `registration.customerId`.
///
/// A record that names a customer belongs to it even if the field may stay
/// empty: showing too little is noticed, showing the data of others is not.
/// On the way over another entity only required associations count.
pub(super) fn path(spec: &EntitySpec, all: &[&EntitySpec]) -> Option<String> {
    search(spec, all, false, DEPTH)
}

/// Like [`path`], for records that cannot exist without their customer.
pub(super) fn required_path(spec: &EntitySpec, all: &[&EntitySpec]) -> Option<String> {
    search(spec, all, true, DEPTH)
}

fn search(spec: &EntitySpec, all: &[&EntitySpec], required: bool, depth: usize) -> Option<String> {
    let links = || {
        let relations = [FIELD_MANY_TO_ONE, FIELD_ONE_TO_ONE];
        spec.fields
            .iter()
            .filter(move |field| relations.contains(&field.kind.as_str()))
    };
    let direct = |link: &FieldSpec| {
        let class = class(&link.target_definition_class);
        if class == CUSTOMER {
            return Some(match link.foreign_key_property_name.as_str() {
                "" => format!("{}.id", link.property_name),
                key => key.to_owned(),
            });
        }
        LEADING
            .iter()
            .find(|(leading, _)| *leading == class)
            .map(|(_, rest)| format!("{}.{rest}", link.property_name))
    };
    let own = links()
        .filter(|link| !required || link.required)
        // A record may name several customers; `customer` is the owner.
        .filter_map(|link| Some((link.property_name != "customer", direct(link)?)))
        .min_by_key(|(other, _)| *other)
        .map(|(_, path)| path)
        // A foreign key without its association.
        .or_else(|| {
            let key = spec.fields.iter().find(|field| {
                field.kind == FIELD_FOREIGN_KEY && class(&field.target_definition_class) == CUSTOMER
            })?;
            (!required || key.required).then(|| key.property_name.clone())
        });
    if own.is_some() || depth == 0 {
        return own;
    }
    links().filter(|link| link.required).find_map(|link| {
        let target = all.iter().find(|target| {
            class(&target.definition_class) == class(&link.target_definition_class)
        })?;
        let rest = search(target, all, required, depth - 1)?;
        Some(format!("{}.{rest}", link.property_name))
    })
}

fn class(name: &str) -> &str {
    name.trim_start_matches('\\')
}
