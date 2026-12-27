//! Diagnostics and inspections of the Administration domain.

pub mod diagnostics;
pub mod inspections;

use swlsp_ide::Domain;

pub const DOMAIN: Domain = Domain {
    id: "administration-diagnostics",
    register: inspections::register,
};
