//! Meteor Admin SDK dataset reads in apps with indexed Shopware entities.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::json;
use swlsp_extension::ExtensionIndexer;
use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionScope, InspectionSpec, Problem, TextDocument};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_parser_js::{
    query as js,
    syntax::{
        JS_ARGUMENT_LIST, JS_ARRAY, JS_IMPORT_STATEMENT, JS_OBJECT, JS_PROGRAM, JS_STRING,
        TK_CLOSE_BRACKET, TK_CLOSE_PAREN, TK_COMMA, TK_KEYWORD, TK_OPEN_BRACE, TK_OPEN_BRACKET,
        TK_OPERATOR, TK_QUESTION, TK_TEMPLATE,
    },
};
use swlsp_shopware_dal as dal;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, rowan::NodeOrToken};
use swlsp_uriutil::filepath;

use super::util::warning;
use crate::diagnostics::{ProjectAnalysis, SummaryHandle, common::javascript_string_content_range};

pub(crate) const MISSING: &str = "shopware.admin.dataset.permission-missing";
pub(crate) const UNFILTERED: &str = "shopware.admin.dataset.unfiltered";

pub(crate) struct AdminDataset {
    pub extensions: Arc<ExtensionIndexer>,
    pub dal: Arc<dal::Index>,
}

// Shopware.ExtensionAPI.publishData IDs identify component properties. Only
// include known entity values, never infer an entity from a property name.
fn dataset_entity(id: &str) -> Option<&'static str> {
    Some(match id {
        "sw-product-detail__product" => "product",
        "sw-order-detail-base__order" => "order",
        "sw-customer-detail__customer" => "customer",
        "sw-sales-channel-detail__salesChannel" => "sales_channel",
        "sw-category-detail__category" => "category",
        "sw-product-detail__cmsPage" | "sw-category-detail__cmsPage" | "sw-cms-detail__page" => {
            "cms_page"
        }
        "sw-manufacturer-detail__manufacturer" => "product_manufacturer",
        "sw-review-detail__review" => "product_review",
        "sw-product-stream-detail__productStream" => "product_stream",
        "sw-property-group-detail__propertyGroup" => "property_group",
        "sw-promotion-detail__promotion" => "promotion",
        "sw-newsletter-recipient-detail__newsletterRecipient" => "newsletter_recipient",
        "sw-mail-template-detail__mailTemplate" => "mail_template",
        "sw-mail-template-detail__mailTemplateType" => "mail_template_type",
        "sw-flow-detail__flow" => "flow",
        "sw-users-permissions-role-detail__role" => "acl_role",
        "sw-users-permissions-user-detail__user" => "user",
        _ => return None,
    })
}

pub(crate) struct Association {
    entity: String,
    collection: bool,
}

// A present field with no association is a scalar. Keep unknown fields distinct.
pub(crate) type Fields = HashMap<String, HashMap<String, Option<Association>>>;

impl ProjectAnalysis for AdminDataset {
    type Summary = Fields;

    const INSPECTION: InspectionSpec = InspectionSpec {
        id: "shopware.admin.dataset",
        description: "Admin SDK dataset selectors requiring missing app read permissions and subscriptions without selectors.",
        domain: "shopware.extensions",
        scope: InspectionScope::Framework,
        languages: &[LanguageId::JavaScript, LanguageId::Vue],
        source: "shopware-lsp",
        codes: &[MISSING, UNFILTERED],
    };

    fn revision(&self) -> u64 {
        // Read the extension repository revision directly: `ExtensionIndexer::revision`
        // includes `php_index`, which would invalidate JS/Vue diagnostics on every PHP edit.
        self.dal
            .revision()
            .wrapping_add(self.extensions.repository().revision())
    }

    fn summary_revision(&self) -> u64 {
        self.dal.revision()
    }

    fn summarize(&self, ctx: &Context) -> Result<Fields, BoxError> {
        let definitions = self.dal.extended_definitions()?;
        let mut by_class: HashMap<&str, &str> = HashMap::with_capacity(definitions.len());
        let mut known_entities: HashSet<&str> = HashSet::with_capacity(definitions.len());
        for definition in &definitions {
            known_entities.insert(definition.name.as_str());
            let class = definition.fully_qualified_class.trim_start_matches('\\');
            if !class.is_empty() {
                by_class.entry(class).or_insert(definition.name.as_str());
            }
        }
        let mut fields = Fields::new();
        for definition in &definitions {
            ctx.check()?;
            if !matches!(definition.kind.as_str(), "entity" | "translation") {
                continue;
            }
            let entity = fields.entry(definition.name.clone()).or_default();
            for field in &definition.fields {
                let target = if field.association {
                    let target_name = if !field.target_entity.is_empty() {
                        known_entities
                            .contains(field.target_entity.as_str())
                            .then_some(field.target_entity.as_str())
                    } else {
                        let class = field.target_class.trim_start_matches('\\');
                        (!class.is_empty())
                            .then(|| by_class.get(class).copied())
                            .flatten()
                    };
                    let Some(target_name) = target_name else {
                        continue;
                    };
                    Some(Association {
                        entity: target_name.to_owned(),
                        collection: field.type_.contains("ToMany")
                            || field.type_.starts_with("Translations")
                            || field.type_ == "ChildrenAssociationField",
                    })
                } else {
                    None
                };
                entity.insert(field.name.clone(), target);
            }
        }
        Ok(fields)
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
        summary: &SummaryHandle<'_, Self>,
    ) -> Result<Vec<Problem>, BoxError> {
        let source = document.source();
        if !source.contains("sw-")
            || !source.contains("data")
            || (!source.contains("get") && !source.contains("subscribe"))
        {
            return Ok(Vec::new());
        }
        let path = swlsp_uriutil::path(&document.uri)?;
        let Some(app) = self.extensions.find_app_for_file(&path)? else {
            return Ok(Vec::new());
        };
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        let scripts = script_roots(&root);
        if scripts.is_empty() {
            return Ok(Vec::new());
        }
        let mut calls = Vec::new();
        for script in &scripts {
            calls.extend(
                js::iter_calls(
                    script,
                    &[
                        "data.get",
                        "data.subscribe",
                        "sw.data.get",
                        "sw.data.subscribe",
                    ],
                )
                .filter_map(|call| request(&call)),
            );
        }
        if calls.is_empty() {
            return Ok(Vec::new());
        }
        let unrelated_data = data_import_is_unrelated(&scripts);
        let reads: HashSet<_> = app
            .permissions
            .iter()
            .filter_map(|p| swlsp_extension::granted_read_entity(&p.operation, &p.entity))
            .collect();
        let has_wildcard_read = reads.contains("*");
        let manifest = filepath::join(&[&app.path, "manifest.xml"]);
        let mut fields: Option<Arc<Fields>> = None;
        let mut problems = Vec::new();
        for request in calls {
            ctx.check()?;
            if unrelated_data && !request.namespaced {
                continue;
            }
            let Some(entity) = dataset_entity(&js::string_value(&request.id)) else {
                continue;
            };
            if has_wildcard_read && request.selectors.is_some() {
                continue;
            }
            let loaded = match &fields {
                Some(fields) => fields,
                None => fields.insert(summary.get()?),
            };
            if !loaded.contains_key(entity) {
                continue;
            }
            let Some(selectors) = request.selectors else {
                if request.subscribe {
                    let mut hint = warning(
                        UNFILTERED,
                        javascript_string_content_range(&request.id, source),
                        "Add selectors to subscribe only to the fields the app needs".to_owned(),
                    );
                    hint.severity = Some(DiagnosticSeverity::HINT);
                    hint.element = Some(request.id.into());
                    problems.push(hint);
                }
                continue;
            };
            let mut reported = HashSet::new();
            for selector in literal_array_strings(&selectors) {
                ctx.check()?;
                let Some((owner, target)) =
                    selected_entities(loaded, entity, &js::string_value(&selector))
                else {
                    continue;
                };
                for name in std::iter::once(owner).chain(target) {
                    if reads.contains(name) || !reported.insert(name) {
                        continue;
                    }
                    let mut problem = warning(
                        MISSING,
                        javascript_string_content_range(&selector, source),
                        format!(
                            "This selector can require read permission for '{name}' in manifest.xml"
                        ),
                    );
                    problem.element = Some(selector.clone().into());
                    problem.payload = Some(json!({"entity":name,"manifest":manifest}));
                    problems.push(problem);
                }
            }
        }
        Ok(problems)
    }
}

struct Request {
    id: SyntaxNode,
    subscribe: bool,
    namespaced: bool,
    selectors: Option<SyntaxNode>,
}

/// The JavaScript program roots of a JS/TS file or the `<script>` blocks of a
/// Vue SFC (skipping `<template>` and `<style>` trees).
fn script_roots(root: &SyntaxNode) -> Vec<SyntaxNode> {
    if root.kind() == JS_PROGRAM {
        return vec![root.clone()];
    }
    root.children()
        .flat_map(|section| section.children())
        .filter(|node| node.kind() == JS_PROGRAM)
        .collect()
}

fn data_import_is_unrelated(scripts: &[SyntaxNode]) -> bool {
    let mut saw_binding = false;
    for script in scripts {
        for import in js::nodes(script, &[JS_IMPORT_STATEMENT]) {
            if !import_binds(&import, "data") {
                continue;
            }
            saw_binding = true;
            let Some(source) = import.descendants().find(|node| node.kind() == JS_STRING) else {
                continue;
            };
            if js::string_value(&source).starts_with("@shopware-ag/meteor-admin-sdk") {
                return false;
            }
        }
    }
    saw_binding
}

fn import_binds(import: &SyntaxNode, binding: &str) -> bool {
    let tokens: Vec<_> = import
        .children_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .filter(|token| !token.kind().is_trivia())
        .collect();
    let Some(from_index) = tokens
        .iter()
        .position(|token| token.kind() == TK_KEYWORD && token.text() == "from")
    else {
        return false;
    };
    let clause = &tokens[..from_index];
    if clause.get(1).is_some_and(|token| token.text() == "type")
        && clause
            .get(2)
            .is_some_and(|token| token.text() != "from" && token.text() != ",")
    {
        return false;
    }
    for (index, token) in clause.iter().enumerate().skip(1) {
        if token.text() != binding {
            continue;
        }
        if clause
            .get(index + 1)
            .is_some_and(|next| next.kind() == TK_KEYWORD && next.text() == "as")
        {
            continue;
        }
        if clause
            .get(index.saturating_sub(1))
            .is_some_and(|prev| prev.text() == "type")
            && clause
                .get(index.saturating_sub(2))
                .is_some_and(|prev| matches!(prev.kind(), TK_OPEN_BRACE | TK_COMMA))
        {
            continue;
        }
        return true;
    }
    false
}

fn is_static_string(node: &SyntaxNode) -> bool {
    if node.kind() != JS_STRING {
        return false;
    }
    !node
        .children_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .any(|token| token.kind() == TK_TEMPLATE && token.text().contains("${"))
}

// A binary or conditional expression can have a literal as its first CST
// child. Only treat the whole argument or property as a static value.
fn compound(node: &SyntaxNode) -> bool {
    node.child_token_of_kinds(&[TK_OPERATOR, TK_QUESTION])
        .is_some()
}

fn has_spread(object: &SyntaxNode) -> bool {
    js::properties(object).iter().any(|property| {
        property
            .children_with_tokens()
            .filter_map(NodeOrToken::into_token)
            .any(|token| token.kind() == TK_OPERATOR && token.text() == "...")
    })
}

fn literal_array_strings(array: &SyntaxNode) -> Vec<SyntaxNode> {
    let mut result = Vec::new();
    let mut item: Option<SyntaxNode> = None;
    let mut invalid = false;
    let flush =
        |result: &mut Vec<SyntaxNode>, item: &mut Option<SyntaxNode>, invalid: &mut bool| {
            if !*invalid
                && let Some(node) = item.take()
                && is_static_string(&node)
            {
                result.push(node);
            }
            *item = None;
            *invalid = false;
        };
    for element in array.children_with_tokens() {
        match element {
            NodeOrToken::Token(token) => match token.kind() {
                TK_OPEN_BRACKET | TK_CLOSE_BRACKET => {}
                TK_COMMA => flush(&mut result, &mut item, &mut invalid),
                kind if kind.is_trivia() => {}
                _ => invalid = true,
            },
            NodeOrToken::Node(node) => {
                if item.is_some() {
                    invalid = true;
                } else {
                    item = Some(node);
                }
            }
        }
    }
    flush(&mut result, &mut item, &mut invalid);
    result
}

fn literal_argument(call: &SyntaxNode, index: usize) -> Option<SyntaxNode> {
    let argument = js::argument(call, index)?;
    if compound(&argument) || argument.children().count() != 1 {
        return None;
    }
    argument.first_child()
}

fn literal_property(property: &SyntaxNode) -> Option<SyntaxNode> {
    if compound(property) || property.children().count() != 2 {
        return None;
    }
    js::property_value(property)
}

fn request(call: &SyntaxNode) -> Option<Request> {
    let subscribe = js::call_method_name(call)? == "subscribe";
    call.child_node_of_kind(JS_ARGUMENT_LIST)?
        .child_token_of_kind(TK_CLOSE_PAREN)?;
    let first = literal_argument(call, 0)?;
    let (id, options) = if subscribe {
        js::argument(call, 1)?;
        let options = match js::argument(call, 2) {
            Some(_) => Some(literal_argument(call, 2)?),
            None => None,
        };
        (first, options)
    } else {
        (literal_property(&js::property(&first, "id")?)?, Some(first))
    };
    if !is_static_string(&id) {
        return None;
    }
    let selectors = if let Some(options) = options {
        if options.kind() != JS_OBJECT || has_spread(&options) {
            return None;
        }
        match js::property(&options, "selectors") {
            Some(property) => Some(literal_property(&property).filter(|v| v.kind() == JS_ARRAY)?),
            None => None,
        }
    } else {
        None
    };
    Some(Request {
        id,
        subscribe,
        namespaced: js::call_name(call)?.starts_with("sw."),
        selectors,
    })
}

// Meteor selectData checks the immediate parent and selected value. Intermediate
// entities are projected into plain objects. Never expand unselected relations.
fn selected_entities<'a>(
    fields: &'a Fields,
    mut entity: &'a str,
    selector: &str,
) -> Option<(&'a str, Option<&'a str>)> {
    let mut parts = selector.split('.').peekable();
    while let Some(part) = parts.next() {
        let association = fields.get(entity)?.get(part)?.as_ref();
        let target = association.map(|a| a.entity.as_str());
        let indexed = parts.peek().is_some_and(|s| {
            *s == "*"
                || s.strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .is_some_and(|i| i.parse::<usize>().is_ok())
        });
        if parts.peek().is_some() && indexed != association.is_some_and(|a| a.collection) {
            return None;
        }
        if indexed {
            parts.next();
        }
        if parts.peek().is_none() {
            return Some((entity, target));
        }
        entity = target?;
    }
    None
}
