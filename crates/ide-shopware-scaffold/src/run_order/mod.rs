//! "What runs here, and in what order?": the services with a tag, the
//! listeners of an event and the decorators of a service, in the order the
//! compiled container runs them.
//!
//! [`container`] applies the rules of Symfony's compiler passes to the
//! indexed services, [`lookup`] finds the chains a target belongs to and
//! [`provider`] offers them to editors and to the MCP server. [`lens`] shows the
//! [`position`] of a class above it.

mod activity;
mod container;
mod lens;
mod lookup;
mod position;
mod provider;

pub use lens::RunOrderCodeLensProvider;
pub use provider::{GET_RUN_ORDER_COMMAND, RunOrderProvider, SHOW_RUN_ORDER_ACTION};
