//! Store checks for broad catch handlers and plugin lifecycle overrides.

use swlsp_parser_php::{query as php, syntax::*};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use super::php_local::php_boolean_literal;
use super::php_semantic::{Run, SHOPWARE_PHP_EMPTY_CATCH_CODE, SHOPWARE_PHP_SILENT_CATCH_CODE};
use super::util::equal_php_name;
use crate::diagnostics::common::{call_target_name, local_call_argument};

const PLUGIN: &str = r"Shopware\Core\Framework\Plugin";

impl Run<'_> {
    pub(super) fn check_plugin_cleanup(&mut self, call: &SyntaxNode) {
        let method = php::call_method_name(call);
        let sql = method.eq_ignore_ascii_case("executeStatement");
        if !sql && !method.eq_ignore_ascii_case("deletePluginConfiguration") {
            return;
        }
        let Some(action) = php::function_like_at(call).filter(|action| {
            action.kind() == PHP_METHOD_DECLARATION && php::method_name(action) == "uninstall"
        }) else {
            return;
        };
        let Some(class) =
            self.class_symbol(action.ancestor_of_kind(PHP_CLASS_DECLARATION).as_ref())
        else {
            return;
        };
        if !class
            .extends()
            .iter()
            .any(|base| equal_php_name(base, PLUGIN))
        {
            return;
        }
        let Some(name) = call_target_name(call) else {
            return;
        };
        if sql {
            if self.deletes_config_namespace(call, &class.name) {
                self.add(
                    super::php_semantic::CONFIG_CLEANUP,
                    name.range_trimmed_trivia(),
                    "Shopware removes declared settings on uninstall when user data may be deleted. Check whether this broader deletion is needed for custom keys".into(),
                );
            }
            return;
        }
        let Some(bundle) = local_call_argument(call, "bundle", 0) else {
            return;
        };
        if php::arguments(call).count() != 1
            || bundle.kind() != PHP_VARIABLE
            || php::variable_name(&bundle) != "this"
        {
            return;
        }
        if let Some(service) = php::call_receiver(call)
            && self.is_instance(
                &service,
                r"Shopware\Core\System\SystemConfig\SystemConfigService",
            )
        {
            self.add(super::php_semantic::CONFIG_CLEANUP, name.range_trimmed_trivia(),
                "Shopware already removes this plugin’s declared configuration on uninstall when user data may be deleted. Review this duplicate call".into());
        }
    }

    fn deletes_config_namespace(&self, call: &SyntaxNode, plugin: &str) -> bool {
        let Some(sql) = local_call_argument(call, "sql", 0).filter(|n| n.kind() == PHP_STRING)
        else {
            return false;
        };
        let text = php::string_value(&sql);
        let pattern = match swlsp_sql::delete_like(&text, "system_config", "configuration_key") {
            Some(swlsp_sql::LikePattern::Literal(value)) => value.to_owned(),
            Some(swlsp_sql::LikePattern::Parameter(key)) => {
                let Some(params) =
                    local_call_argument(call, "params", 1).filter(|n| n.kind() == PHP_ARRAY)
                else {
                    return false;
                };
                let items = php::array_items(&params);
                let [item] = items.as_slice() else {
                    return false;
                };
                if !php::array_item_key(item).is_some_and(|k| php::string_value(&k) == key) {
                    return false;
                }
                let Some(value) = php::array_item_value(item).and_then(|v| self.config_pattern(&v))
                else {
                    return false;
                };
                value
            }
            None => return false,
        };
        matches!(pattern.strip_prefix(plugin), Some(".config.%" | ".%"))
    }

    /// Accept a direct value or a single known prefix followed by a wildcard.
    fn config_pattern(&self, value: &SyntaxNode) -> Option<String> {
        let single = |node: &SyntaxNode| {
            let mut values = self.expression_strings(Some(node));
            (values.len() == 1).then(|| values.pop()).flatten()
        };
        if value.kind() != PHP_BINARY_EXPRESSION || php::expression_operator(value) != "." {
            return single(value);
        }
        let mut operands = value.children();
        let prefix = single(&operands.next()?)?;
        let suffix = single(&operands.next()?)?;
        (suffix == "%" && operands.next().is_none()).then(|| prefix + "%")
    }

    pub(super) fn check_catch(&mut self, clause: &SyntaxNode) {
        let Some(block) = php::direct_child(clause, PHP_BLOCK) else {
            return;
        };
        let mut statements = block.children();
        let first = statements.next();
        if statements.next().is_some()
            || first.as_ref().is_some_and(|s| !silent_return(s))
            || block.child_token_of_kind(TK_CLOSE_BRACE).is_none()
            || has_comment(&block)
        {
            return;
        }
        let Some(ty) = php::direct_child(clause, PHP_TYPE) else {
            return;
        };
        let broad = php::nodes(&ty, &[PHP_NAME]).iter().any(|name| {
            self.references_in(name.range_trimmed_trivia())
                .flat_map(|r| r.qualified_names())
                .any(|n| equal_php_name(n, "Throwable") || equal_php_name(n, "Exception"))
        });
        if !broad {
            return;
        }
        if let Some(ret) = first {
            self.add(
                SHOPWARE_PHP_SILENT_CATCH_CODE,
                ret.range_trimmed_trivia(),
                "This broad catch silently returns a fallback. Handle the failure or document why it is safe to ignore".to_owned(),
            );
        } else {
            self.add(
                SHOPWARE_PHP_EMPTY_CATCH_CODE,
                block.range_trimmed_trivia(),
                "This empty catch block hides every failure; handle it, log it, or say in a comment why it can be ignored".to_owned(),
            );
        }
    }
}

fn has_comment(node: &SyntaxNode) -> bool {
    node.descendants_with_tokens()
        .any(|item| matches!(item.kind(), TK_LINE_COMMENT | TK_BLOCK_COMMENT))
}

fn silent_return(statement: &SyntaxNode) -> bool {
    if statement.kind() != PHP_RETURN_STATEMENT
        || statement.child_token_of_kind(TK_SEMICOLON).is_none()
    {
        return false;
    }
    let mut children = statement.children();
    let Some(value) = children.next() else {
        return false;
    };
    children.next().is_none()
        && match value.kind() {
            PHP_BOOLEAN | PHP_NULL => php_boolean_literal(Some(&value)) == Some(false),
            PHP_ARRAY => {
                value.children().next().is_none()
                    && value.child_token_of_kind(TK_OPEN_BRACKET).is_some()
                    && value.child_token_of_kind(TK_CLOSE_BRACKET).is_some()
            }
            _ => false,
        }
}
