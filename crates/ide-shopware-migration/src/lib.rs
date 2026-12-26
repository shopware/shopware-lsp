//! Versioned Shopware upgrade inspections and the Criteria ID-filter check.

pub mod diagnostics;
pub mod inspections;

use swlsp_ide::{Domain, Registrar, Services};

pub const DOMAIN: Domain = Domain {
    id: "shopware-migration",
    register,
};

fn register(server: &Registrar<'_>, s: &Services) {
    inspections::register(server, s);
}
