//! Custom LSP commands of the Administration domain.

mod component_catalog;

pub use component_catalog::{
    AdminComponentCatalogProvider, GET_ADMIN_COMPONENT_COMMAND, LIST_ADMIN_COMPONENTS_COMMAND,
};

#[cfg(test)]
mod tests;
