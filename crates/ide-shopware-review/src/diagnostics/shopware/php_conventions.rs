//! Shopware conventions: contexts are passed down, and system config is read
//! for the current sales channel.

use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::*;
use swlsp_php::DocumentTypeExt as _;
use swlsp_php_semantic::SymbolKind;
use swlsp_php_types::Kind as TypeKind;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_textutil::{eq_ignore_case, lowercase};

use super::php_semantic::{
    Run, SHOPWARE_PHP_CLI_ROUTE_CODE, SHOPWARE_PHP_DEFAULT_CONTEXT_CODE,
    SHOPWARE_PHP_SYSTEM_CONFIG_SALES_CHANNEL_CODE,
};
use super::util::equal_php_name;
use crate::diagnostics::common::{call_target_name, local_call_argument, unwrap_php_parentheses};

const CONTEXT_CLASS: &str = "Shopware\\Core\\Framework\\Context";
const SYSTEM_CONFIG_SERVICE_CLASS: &str =
    "Shopware\\Core\\System\\SystemConfig\\SystemConfigService";
const SALES_CHANNEL_CONTEXT_CLASS: &str =
    "Shopware\\Core\\System\\SalesChannel\\SalesChannelContext";
const SALES_CHANNEL_EVENT: &str = r"Shopware\Core\Framework\Event\ShopwareSalesChannelEvent";

enum ChannelSource {
    Context,
    Event,
}

const SYSTEM_CONFIG_READERS: [&str; 5] = ["get", "getstring", "getint", "getfloat", "getbool"];

impl Run<'_> {
    /// `Context::createDefaultContext()`, once Shopware offers
    /// `createCLIContext()` for the command line.
    pub(super) fn check_context_creation(&mut self, call: &SyntaxNode) {
        let method = phpquery::call_method_name(call);
        let cli = eq_ignore_case(&method, "createCLIContext");
        if !cli && !eq_ignore_case(&method, "createDefaultContext") {
            return;
        }
        let class = phpquery::direct_child(call, PHP_NAME);
        let has_cli_context = self
            .resolved_symbols(class.as_ref(), SymbolKind::Class)
            .iter()
            .any(|class| {
                equal_php_name(&class.fully_qualified, CONTEXT_CLASS)
                    && !self
                        .snapshot
                        .members(class.id.as_str(), "createCLIContext")
                        .is_empty()
            });
        if !has_cli_context {
            return;
        }
        let range = call_target_name(call).map_or_else(
            || call.range_trimmed_trivia(),
            |name| name.range_trimmed_trivia(),
        );
        if cli {
            if let Some(action) = phpquery::function_like_at(call)
                && action.kind() == PHP_METHOD_DECLARATION
                && phpquery::attributes(&action)
                    .iter()
                    .any(|a| self.is_route(a))
            {
                self.add(
                    SHOPWARE_PHP_CLI_ROUTE_CODE,
                    range,
                    "Use the request context in this route to preserve the caller’s permissions and language".to_owned(),
                );
            }
            return;
        }
        self.add(
            SHOPWARE_PHP_DEFAULT_CONTEXT_CODE,
            range,
            "Do not create a default context: pass the context down from the controller, or use \
             Context::createCLIContext() on the command line"
                .to_owned(),
        );
    }

    /// A system config read that ignores the sales channel context the
    /// surrounding function received.
    pub(super) fn check_system_config_call(&mut self, call: &SyntaxNode) {
        let method = phpquery::call_method_name(call);
        if !SYSTEM_CONFIG_READERS.contains(&lowercase(&method).as_str()) {
            return;
        }
        let Some(receiver) = phpquery::call_receiver(call) else {
            return;
        };
        if !self.is_instance(&receiver, SYSTEM_CONFIG_SERVICE_CLASS) {
            return;
        }
        let Some(source) = self.channel_source(call) else {
            return;
        };
        let Some(sales_channel) = local_call_argument(call, "salesChannelId", 1) else {
            let range = call_target_name(call).map_or_else(
                || call.range_trimmed_trivia(),
                |name| name.range_trimmed_trivia(),
            );
            let advice = match source {
                ChannelSource::Context => "pass the sales channel ID of the SalesChannelContext",
                ChannelSource::Event => {
                    "pass the ID from the event’s getSalesChannelContext()->getSalesChannelId()"
                }
            };
            self.add(
                SHOPWARE_PHP_SYSTEM_CONFIG_SALES_CHANNEL_CODE,
                range,
                format!("SystemConfigService::{method}() reads the global value; {advice}"),
            );
            return;
        };
        // A subscriber can explicitly choose another scope, including
        // global settings, or derive the channel ID from a different event.
        if matches!(source, ChannelSource::Event) {
            return;
        }
        let sales_channel = unwrap_php_parentheses(&sales_channel);
        if self.is_sales_channel_id(&sales_channel) {
            return;
        }
        self.add(
            SHOPWARE_PHP_SYSTEM_CONFIG_SALES_CHANNEL_CODE,
            sales_channel.range_trimmed_trivia(),
            format!(
                "SystemConfigService::{method}() should receive the sales channel ID of the \
                 SalesChannelContext"
            ),
        );
    }

    /// Prefer a direct context over an event. Do not guess from a class
    /// suffix or from an arbitrary getSalesChannelContext method.
    fn channel_source(&self, node: &SyntaxNode) -> Option<ChannelSource> {
        let mut event = None;
        for name in node
            .ancestors()
            .filter(|ancestor| {
                matches!(
                    ancestor.kind(),
                    PHP_METHOD_DECLARATION
                        | PHP_FUNCTION_DECLARATION
                        | PHP_CLOSURE
                        | PHP_ARROW_FUNCTION
                )
            })
            .flat_map(|function| phpquery::parameters(&function))
            .filter_map(|parameter| phpquery::direct_child(&parameter, PHP_TYPE))
            .flat_map(|ty| phpquery::nodes(&ty, &[PHP_NAME]))
        {
            for class in self
                .references_in(name.range_trimmed_trivia())
                .filter(|r| r.kind == swlsp_php_semantic::NameKind::Class)
                .flat_map(|r| r.qualified_names())
            {
                if self
                    .snapshot
                    .is_subtype_of(class, SALES_CHANNEL_CONTEXT_CLASS)
                {
                    return Some(ChannelSource::Context);
                }
                if self.snapshot.is_subtype_of(class, SALES_CHANNEL_EVENT) {
                    event = Some(ChannelSource::Event);
                }
            }
        }
        event
    }

    /// `$context->getSalesChannelId()`, `$context->getSalesChannel()->getId()`
    /// or a string variable holding one of them.
    fn is_sales_channel_id(&self, expression: &SyntaxNode) -> bool {
        match expression.kind() {
            PHP_VARIABLE => matches!(
                self.semantic.type_of(expression).ty.kind(),
                TypeKind::String | TypeKind::LiteralString
            ),
            PHP_MEMBER_CALL => {
                let method = lowercase(&phpquery::call_method_name(expression));
                let Some(receiver) = phpquery::call_receiver(expression) else {
                    return false;
                };
                match method.as_str() {
                    "getsaleschannelid" => self.is_instance(&receiver, SALES_CHANNEL_CONTEXT_CLASS),
                    "getid" => {
                        receiver.kind() == PHP_MEMBER_CALL
                            && eq_ignore_case(
                                &phpquery::call_method_name(&receiver),
                                "getSalesChannel",
                            )
                            && phpquery::call_receiver(&receiver).is_some_and(|context| {
                                self.is_instance(&context, SALES_CHANNEL_CONTEXT_CLASS)
                            })
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }
}
