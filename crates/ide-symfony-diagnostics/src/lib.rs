//! Symfony diagnostics and inspections: service container, routing, console,
//! container constants, duplicate definitions, and embedded languages.

pub mod diagnostics;
pub mod inspections;

use swlsp_ide::{Domain, Registrar, Services};

pub const DOMAIN: Domain = Domain {
    id: "symfony-diagnostics",
    register,
};

fn register(server: &Registrar<'_>, s: &Services) {
    inspections::register(server, s);
}
