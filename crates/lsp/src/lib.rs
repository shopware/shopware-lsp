//! The LSP core: JSON-RPC transport and ordered
//! dispatch, open-document snapshots, provider interfaces and fan-out,
//! layered configuration, diagnostics scheduling, typed inspections with
//! bound quick fixes, and validated code-action edits.
//!
//! # Transport
//!
//! `Content-Length` JSON-RPC 2.0 framing runs on a small Tokio runtime at the
//! I/O edge while analysis stays synchronous. Incoming frames are handled in
//! arrival order: `$/cancelRequest` cancels queued or running requests before
//! entering the queue, client responses route directly back to pending
//! server-to-client calls, and everything else is enqueued onto one worker
//! thread that executes requests and document notifications strictly in arrival
//! order (so a `didChange` can never race a completion). Cancellation is a
//! token checked cooperatively by providers, not a dropped future, and
//! diagnostics/indexing run on lifecycle-managed background threads. Blocking
//! streams (stdio, sockets, in-process pipes) reach the runtime through
//! [`async_io`].
//!
//! # Positions
//!
//! Providers work with byte offsets into immutable snapshots. UTF-16
//! conversion happens only at the protocol boundary through the snapshot's
//! [`swlsp_syntax::LineIndex`].

pub mod async_io;
mod capabilities;
mod client;
mod code_action;
mod comment_suppression;
mod configuration;
mod context;
mod diagnostics;
mod document;
mod features;
mod fix_all;
pub mod fixture;
mod inspection;
mod providers;
mod rewrite;
mod server;
mod transport;
mod vue_context;
mod workspace;
mod workspace_diagnostics;

pub use client::{CLIENT_PROTOCOL_VERSION, ClientContractError, PresentationProfile};
pub use code_action::{
    DocumentError, PlanValidationError, WorkspaceEditHost, add_document_replacement,
    is_stale_error, resolve_optional_document,
};
pub use comment_suppression::comment_suppression_reader;
pub use configuration::{
    ConfigurationCatalog, ConfigurationDiagnostic, ConfigurationInspection, ConfigurationIssue,
    ConfigurationReloadResult,
};
pub use context::{
    BoxError, CancellationToken, Cancelled, Context, RpcError, codes, is_cancellation,
};
pub use diagnostics::{DIAGNOSTICS_DEBOUNCE, InspectionAudit, protocol_range, text_range};
pub use document::{
    DidClose, DidOpenOrChange, DocumentManager, DocumentObserver, SyntaxContext, TextDocument,
    parse_path,
};
pub use inspection::{
    BoundFix, CommandQuickFix, DiagnosticId, DocumentResolver, DocumentSnapshot, FixContext, FixId,
    FixPresentation, FixResolution, INSPECTION_REFERENCE_URL, Inspection, InspectionDefinition,
    InspectionScope, InspectionSpec, Problem, ProblemDefinition, ProblemReporter, QuickFix,
    REMOVE_ELEMENT_FIX_ID, RewriteQuickFix, RuleHelp, RuleSpec, SuppressionReader, Suppressions,
    bind_fix, rule_reference_slug, rule_reference_url,
};
pub use providers::*;
pub use rewrite::compile_workspace_edit;
pub use server::{CloseError, Server, WeakServer};
pub use transport::CallError;
pub use vue_context::effective_syntax_language;
pub use workspace::{InitializeError, WorkspaceFactory, WorkspaceRuntime};

#[cfg(test)]
mod tests;
