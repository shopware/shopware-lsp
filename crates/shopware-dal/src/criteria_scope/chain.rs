//! Follow the object returned by a Criteria expression. Only calls returning
//! the same instance can connect a search to an earlier field on that object.
use swlsp_parser_js::{query as jsquery, syntax::*};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use super::{Holder, literal_argument, local_name};

pub(super) fn receiver(call: &SyntaxNode) -> Option<SyntaxNode> {
    let callee = jsquery::call_callee(call)?;
    (callee.kind() == JS_MEMBER_EXPRESSION).then_some(())?;
    callee.first_child()
}

/// A repository receiving a child Criteria tells us nothing about its parent.
pub(super) fn root(expression: SyntaxNode) -> Option<Holder> {
    let (holder, associations) = trace(expression)?;
    associations.is_empty().then_some(holder)
}

/// Walk receivers, never arguments. The JS parser wraps the entire fluent
/// expression in the unary `new` node, including calls after the constructor.
pub(super) fn trace(mut expression: SyntaxNode) -> Option<(Holder, Vec<String>)> {
    let mut associations = Vec::new();
    let holder = loop {
        match expression.kind() {
            JS_PARENTHESIZED | JS_UNARY_EXPRESSION => {
                if expression.kind() == JS_UNARY_EXPRESSION
                    && expression.child_token_of_kind(TK_KEYWORD)?.text() != "new"
                {
                    return None;
                }
                let child = expression.first_child()?;
                if child.next_sibling().is_some() {
                    return None;
                }
                expression = child;
            }
            JS_IDENTIFIER => break Holder::Local(local_name(&expression)?),
            JS_MEMBER_EXPRESSION => break Holder::Member(jsquery::this_member(&expression)?),
            JS_CALL_EXPRESSION => {
                let method = jsquery::call_method_name(&expression)?;
                match method.as_str() {
                    "Criteria"
                        if matches!(
                            jsquery::call_name(&expression).as_deref(),
                            Some("Criteria" | "Shopware.Data.Criteria")
                        ) =>
                    {
                        break Holder::Creation(expression.text_range());
                    }
                    "getAssociation" | "getAssociationCriteria" => {
                        // Keep an unresolved hop for dynamic paths. Dropping it
                        // would check the child against the parent definition.
                        let value = literal_argument(&expression)
                            .map(|string| jsquery::string_value(&string))
                            .unwrap_or_default();
                        if method == "getAssociation" {
                            associations.extend(value.split('.').rev().map(str::to_owned));
                        } else {
                            associations.push(value);
                        }
                    }
                    "addAssociation" | "addFields" | "addFilter" | "addPostFilter"
                    | "addSorting" | "addAggregation" | "addGroupField" | "addGrouping"
                    | "addQuery" | "addIncludes" | "setTitle" | "setIds" | "setTotalCountMode"
                    | "setPage" | "setLimit" | "setTerm" => {}
                    _ => {
                        // A component may construct the Criteria in a method.
                        let callee = jsquery::call_callee(&expression)?;
                        if callee.kind() != JS_MEMBER_EXPRESSION {
                            return None;
                        }
                        break Holder::Member(jsquery::this_member(&callee)?);
                    }
                }
                expression = receiver(&expression)?;
            }
            _ => return None,
        }
    };
    associations.reverse();
    Some((holder, associations))
}
