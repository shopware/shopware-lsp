//! `shopware/extension-points/get` and the code action that opens it.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;
use serde_json::Value;
use swlsp_ide::analytics::request::{Field, decode, present};
use swlsp_ide::codeaction::command_action;
use swlsp_language::LanguageId;
use swlsp_lsp::{
    ActionProvider, BoxError, CodeActionRequest, CommandFunc, CommandProvider, Context,
    WorkspaceEditHost,
};
use swlsp_lsp_protocol::{self as protocol, CodeActionKind};
use swlsp_parser_php::query as phpquery;
use swlsp_parser_twig::query as twigquery;
use swlsp_php::PhpIndex;
use swlsp_php_semantic::SymbolKind;
use swlsp_symfony::{RouteIndexer, ServiceIndex};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use super::contract::vendor;
use super::lookup::{ExtensionPoints, Lookup, Unknown};

/// The client command of the code action: `(target, uri)`.
pub const SHOW_EXTENSION_POINTS_ACTION: &str = "shopware.showExtensionPoints";
/// The server command: `{ "target": string }`.
pub const GET_EXTENSION_POINTS_COMMAND: &str = "shopware/extension-points/get";

/// How many targets the code action remembers per workspace revision.
const REMEMBERED: usize = 256;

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

/// Whether a target can be changed, for one state of the indexes. An editor
/// asks for code actions on every cursor movement.
#[derive(Default)]
struct Offers {
    revision: (u64, u64, u64),
    targets: HashMap<String, Option<String>>,
}

#[derive(Clone)]
pub struct ExtensionPointProvider {
    lookup: Lookup,
    offers: Arc<Mutex<Offers>>,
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
        let revision = (
            self.lookup.php.revision(),
            self.lookup
                .services
                .as_ref()
                .map_or(0, |index| index.revision()),
            self.lookup
                .routes
                .as_ref()
                .map_or(0, |index| index.revision()),
        );
        {
            let mut offers = self.offers.lock().unwrap_or_else(PoisonError::into_inner);
            if offers.revision != revision || offers.targets.len() >= REMEMBERED {
                *offers = Offers {
                    revision,
                    ..Offers::default()
                };
            }
            if let Some(title) = offers.targets.get(target) {
                return title.clone();
            }
        }
        let title = match self.get(ctx, target) {
            Ok(found) if !found.ways.is_empty() => {
                let class = found.target.class_name.rsplit('\\').next();
                let class = class.unwrap_or_default();
                Some(if found.target.method.is_empty() {
                    class.to_owned()
                } else {
                    format!("{class}::{}()", found.target.method)
                })
            }
            Ok(_) => None,
            // An interrupted lookup says nothing about the target.
            Err(_) if ctx.is_cancelled() => return None,
            Err(_) => None,
        };
        let mut offers = self.offers.lock().unwrap_or_else(PoisonError::into_inner);
        if offers.revision == revision {
            offers.targets.insert(target.to_owned(), title.clone());
        }
        title
    }

    fn php_target(&self, request: &CodeActionRequest, node: &SyntaxNode) -> Option<String> {
        let context = swlsp_lsp_phpanalysis::request_context(&self.lookup.php, &request.syntax)?;
        if swlsp_symfony::is_php_route_name_in_context(Some(&context), node) {
            return Some(phpquery::string_value(node));
        }
        let offset = node.range_trimmed_trivia().start().into();
        let symbol = swlsp_php::symbol_at(&context.document, &context.snapshot, offset)?;
        let (class, method) = match symbol.kind {
            SymbolKind::Class | SymbolKind::Interface => (symbol, String::new()),
            SymbolKind::Method => (
                context.snapshot.symbol(&symbol.container)?,
                format!("::{}", symbol.name),
            ),
            _ => return None,
        };
        // Whoever has their own class open changes the class.
        let own = request
            .document
            .as_ref()
            .and_then(|document| swlsp_uriutil::path(&document.uri).ok())
            .is_some_and(|path| path == class.path.as_str())
            && !class.path.replace('\\', "/").contains("/vendor/")
            && vendor(&class.fully_qualified) != "Shopware";
        (!own).then(|| format!("{}{method}", class.fully_qualified))
    }

    /// The route, service or class at the cursor.
    fn target(&self, request: &CodeActionRequest) -> Option<String> {
        let (document, node) = (request.document.as_ref()?, request.node.as_ref()?);
        let target = match document.language? {
            LanguageId::Php => self.php_target(request, node)?,
            LanguageId::Twig => {
                let routes = self.lookup.routes.as_ref()?;
                routes
                    .twig_calls
                    .is_route_name(&document.uri, node)
                    .then(|| twigquery::literal_string_at(node))
                    .flatten()
                    .and_then(|literal| twigquery::string_value(&literal))?
            }
            LanguageId::Xml if swlsp_symfony::xml_service_is_service_reference(node) => {
                swlsp_symfony::xml_service_reference_name(node)?
            }
            LanguageId::Yaml if swlsp_symfony::is_yaml_argument_service_id(node) => {
                swlsp_symfony::yaml_service_reference_name(node)?
            }
            _ => return None,
        };
        (!target.is_empty()).then_some(target)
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
        let Some(target) = self.target(request) else {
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
