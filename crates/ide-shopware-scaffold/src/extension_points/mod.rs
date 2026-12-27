//! "How do I change this?": the ways to change what a service or a route
//! does from an extension.
//!
//! [`lookup`] reads them from the indexes and the source of the service,
//! [`provider`] offers them to editors and to the MCP server. Every way names
//! the scaffold that writes it, see [`crate::scaffold`].

pub(crate) mod contract;
pub(crate) mod cursor;
pub(crate) mod lookup;
pub(crate) mod offers;
mod provider;
mod source;

pub use provider::{
    ExtensionPointProvider, GET_EXTENSION_POINTS_COMMAND, SHOW_EXTENSION_POINTS_ACTION,
};

#[cfg(test)]
mod tests;
