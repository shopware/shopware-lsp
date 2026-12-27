//! `shopware/run-order/get` and the code action that opens it.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use swlsp_event::{Index as EventIndex, ReferenceRole};
use swlsp_extension::ExtensionIndexer;
use swlsp_ide::analytics::request::{Field, decode, present};
use swlsp_ide::codeaction::command_action;
use swlsp_language::LanguageId;
use swlsp_lsp::{
    ActionProvider, BoxError, CodeActionRequest, CommandFunc, CommandProvider, Context,
    WorkspaceEditHost,
};
use swlsp_lsp_protocol::{self as protocol, CodeActionKind};
use swlsp_parser_php::query as phpquery;
use swlsp_php::PhpIndex;
use swlsp_symfony::{PhpConfigReferenceKind, RouteIndexer, ServiceIndex};

use super::lens::RunOrderCodeLensProvider;
use super::lookup::{Revision, RunOrder, RunOrderLookup};
use crate::extension_points::cursor::cursor_target;
use crate::extension_points::lookup::{Lookup, Unknown};
use crate::extension_points::offers::Offers;

/// The client command of the code action: `(target, uri)`.
pub const SHOW_RUN_ORDER_ACTION: &str = "shopware.showRunOrder";
pub use swlsp_scaffold_protocol::GET_RUN_ORDER_COMMAND;

/// The answer of the command: the chains, or why there are none.
#[derive(Debug, Default, Serialize)]
struct Response {
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    found: Option<RunOrder>,
    #[serde(skip_serializing_if = "String::is_empty")]
    error: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    similar: Vec<String>,
}

#[derive(Clone)]
pub struct RunOrderProvider {
    lookup: RunOrderLookup,
    offers: Arc<Offers<Revision>>,
}

impl RunOrderProvider {
    pub fn new(
        php: PhpIndex,
        services: Arc<ServiceIndex>,
        routes: Option<Arc<RouteIndexer>>,
        events: Option<Arc<EventIndex>>,
        extensions: Arc<ExtensionIndexer>,
        documents: Arc<dyn WorkspaceEditHost>,
    ) -> Self {
        Self {
            lookup: RunOrderLookup {
                targets: Lookup {
                    php,
                    services: Some(services.clone()),
                    routes,
                    documents: documents.clone(),
                },
                services,
                events,
                extensions,
                documents,
                container: Arc::default(),
            },
            offers: Arc::default(),
        }
    }

    /// The code lenses, which share what this provider has read.
    pub fn code_lenses(&self) -> RunOrderCodeLensProvider {
        RunOrderCodeLensProvider::new(self.lookup.clone())
    }

    fn command(&self, ctx: &Context, args: Option<&Value>) -> Result<Value, BoxError> {
        let value = present(args).ok_or("missing run order request")?;
        let request = decode(value, &[("target", Field::String)])
            .map_err(|error| format!("invalid run order request: {error}"))?;
        let response = match self.lookup.find(ctx, &request.string("target")) {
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

    /// The event or the tag at the cursor, or what the extension points find.
    fn target(&self, request: &CodeActionRequest) -> Option<String> {
        let (document, node) = (request.document.as_ref()?, request.node.as_ref()?);
        let language = document.language?;
        let tag = match language {
            LanguageId::Php => (swlsp_symfony::php_config_reference_at(node)
                == PhpConfigReferenceKind::Tag)
                .then(|| phpquery::string_value(node)),
            LanguageId::Xml
                if swlsp_symfony::xml_service_is_tag_element(node)
                    || swlsp_symfony::xml_service_is_argument_tag(node) =>
            {
                swlsp_parser_xml::query::attribute_at(node)
                    .and_then(|attribute| swlsp_parser_xml::query::attribute_value(&attribute))
            }
            _ => None,
        };
        if let Some(tag) = tag.filter(|tag| !tag.is_empty() && !tag.starts_with("kernel.")) {
            return Some(tag);
        }
        if self.lookup.events.is_some()
            && let Some(root) = request.root.as_ref()
        {
            let context =
                swlsp_lsp_phpanalysis::request_context(&self.lookup.targets.php, &request.syntax);
            let path = swlsp_uriutil::path(&document.uri).unwrap_or_default();
            let reference = swlsp_event::reference_at(context.as_ref(), &path, root, node);
            if let Some(reference) = reference
                && reference.role == ReferenceRole::Event
                && !reference.name.is_empty()
            {
                return Some(reference.name);
            }
        }
        cursor_target(&self.lookup.targets, request).map(|target| target.name)
    }

    fn title(&self, ctx: &Context, target: &str) -> Option<String> {
        self.offers.title(ctx, self.lookup.revision(), target, || {
            let found = self.lookup.find(ctx, target)?;
            let ordered = found
                .chains
                .iter()
                .any(|chain| chain.entries.len() > 1 || !chain.inactive.is_empty());
            Ok(ordered.then_some(found.target.label))
        })
    }
}

impl ActionProvider for RunOrderProvider {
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
        let Some(target) = self.target(request) else {
            return Vec::new();
        };
        let Some(title) = self.title(ctx, &target) else {
            return Vec::new();
        };
        vec![command_action(
            &format!("Shopware: What runs for {title}, in what order?"),
            CodeActionKind::REFACTOR_REWRITE,
            "Show what runs here, and in what order",
            SHOW_RUN_ORDER_ACTION,
            vec![
                Value::from(target),
                Value::from(request.params.text_document.uri.clone()),
            ],
        )]
    }
}

impl CommandProvider for RunOrderProvider {
    fn commands(&self, _ctx: &Context) -> BTreeMap<String, CommandFunc> {
        let provider = self.clone();
        let get: CommandFunc = Arc::new(move |ctx, args| provider.command(ctx, args));
        BTreeMap::from([(GET_RUN_ORDER_COMMAND.to_owned(), get)])
    }
}
