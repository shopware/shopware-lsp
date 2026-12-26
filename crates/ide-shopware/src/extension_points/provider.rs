//! `shopware/extension-points/get` and the code action that opens it.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use swlsp_ide::analytics::request::{Field, decode, present};
use swlsp_ide::codeaction::command_action;
use swlsp_lsp::{
    ActionProvider, BoxError, CodeActionRequest, CommandFunc, CommandProvider, Context,
    WorkspaceEditHost,
};
use swlsp_lsp_protocol::{self as protocol, CodeActionKind};
use swlsp_php::PhpIndex;
use swlsp_symfony::{RouteIndexer, ServiceIndex};

use super::cursor::cursor_target;
use super::lookup::{ExtensionPoints, Lookup, Unknown};
use super::offers::Offers;

/// The client command of the code action: `(target, uri)`.
pub const SHOW_EXTENSION_POINTS_ACTION: &str = "shopware.showExtensionPoints";
/// The server command: `{ "target": string }`.
pub const GET_EXTENSION_POINTS_COMMAND: &str = "shopware/extension-points/get";

/// The answer of the command: the ways, or why there are none.
#[derive(Debug, Default, Serialize)]
struct Response {
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    found: Option<ExtensionPoints>,
    #[serde(skip_serializing_if = "String::is_empty")]
    error: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    similar: Vec<String>,
}

#[derive(Clone)]
pub struct ExtensionPointProvider {
    lookup: Lookup,
    offers: Arc<Offers<(u64, u64, u64)>>,
}

impl ExtensionPointProvider {
    pub fn new(
        php: PhpIndex,
        services: Option<Arc<ServiceIndex>>,
        routes: Option<Arc<RouteIndexer>>,
        documents: Arc<dyn WorkspaceEditHost>,
    ) -> Self {
        Self {
            lookup: Lookup {
                php,
                services,
                routes,
                documents,
            },
            offers: Arc::default(),
        }
    }

    pub fn get(&self, ctx: &Context, target: &str) -> Result<ExtensionPoints, BoxError> {
        self.lookup.find(ctx, target)
    }

    fn command(&self, ctx: &Context, args: Option<&Value>) -> Result<Value, BoxError> {
        let value = present(args).ok_or("missing extension point request")?;
        let request = decode(value, &[("target", Field::String)])
            .map_err(|error| format!("invalid extension point request: {error}"))?;
        let response = match self.get(ctx, &request.string("target")) {
            Ok(found) => Response {
                found: Some(found),
                ..Response::default()
            },
            Err(error) => {
                let unknown = error.downcast::<Unknown>()?;
                Response {
                    error: unknown.message,
                    similar: unknown.similar,
                    ..Response::default()
                }
            }
        };
        Ok(serde_json::to_value(response)?)
    }

    /// What to call `target` in the title of the action; `None` when nothing
    /// can be offered for it.
    fn title(&self, ctx: &Context, target: &str) -> Option<String> {
        self.offers.title(ctx, self.lookup.revision(), target, || {
            let found = self.get(ctx, target)?;
            Ok((!found.ways.is_empty()).then(|| found.target.label()))
        })
    }
}

impl ActionProvider for ExtensionPointProvider {
    fn code_action_kinds(&self) -> Vec<CodeActionKind> {
        vec![CodeActionKind::REFACTOR_REWRITE]
    }

    fn get_code_actions(
        &self,
        ctx: &Context,
        request: &CodeActionRequest,
    ) -> Vec<protocol::CodeAction> {
        if ctx.is_cancelled() {
            return Vec::new();
        }
        // Whoever has their own class open changes the class.
        let Some(target) = cursor_target(&self.lookup, request)
            .filter(|target| !target.own)
            .map(|target| target.name)
        else {
            return Vec::new();
        };
        let Some(title) = self.title(ctx, &target) else {
            return Vec::new();
        };
        vec![command_action(
            &format!("Shopware: How do I change {title}?"),
            CodeActionKind::REFACTOR_REWRITE,
            "Show the ways to change this",
            SHOW_EXTENSION_POINTS_ACTION,
            vec![
                Value::from(target),
                Value::from(request.params.text_document.uri.clone()),
            ],
        )]
    }
}

impl CommandProvider for ExtensionPointProvider {
    fn commands(&self, _ctx: &Context) -> BTreeMap<String, CommandFunc> {
        let provider = self.clone();
        let get: CommandFunc = Arc::new(move |ctx, args| provider.command(ctx, args));
        BTreeMap::from([(GET_EXTENSION_POINTS_COMMAND.to_owned(), get)])
    }
}
