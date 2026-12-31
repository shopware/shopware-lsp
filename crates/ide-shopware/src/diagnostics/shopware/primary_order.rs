//! Reads of the first or last delivery or transaction of an order, where the
//! order names its primary one.

use std::sync::Arc;

use swlsp_ide::inspections::rewrite_node_fix;
use swlsp_language::LanguageId;
use swlsp_lsp::{
    BoxError, Context, InspectionScope, InspectionSpec, Problem, RuleSpec, TextDocument,
};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_parser_js::syntax::JS_PARENTHESIZED;
use swlsp_parser_php::query as php;
use swlsp_parser_php::syntax::{PHP_IF_STATEMENT, PHP_MEMBER_CALL, PHP_TERNARY_EXPRESSION};
use swlsp_parser_twig::syntax::{
    HTML_COMMENT, HTML_TEXT, TWIG_COMMENT, TWIG_CONDITIONAL_EXPRESSION, TWIG_IF,
};
use swlsp_php::{DocumentTypeExt as _, PhpIndex};
use swlsp_php_semantic::Snapshot;
use swlsp_php_types::{Kind as TypeKind, Type};
use swlsp_syntax::{Kind, SyntaxNode, SyntaxNodeExt, TextRange};

use crate::dal_criteria::CriteriaEntities;
use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer};

const PRIMARY: &str = "shopware.order.primary-reference";
const FLAG: &str = "v6.8.0.0";
const ORDER_ENTITY: &str = "Shopware\\Core\\Checkout\\Order\\OrderEntity";
/// Shopware 6.7.1 added both associations.
const ADDED: (i64, i64, i64) = (6, 7, 1);

pub(crate) struct PrimaryOrderAnalyzer {
    pub criteria: CriteriaEntities,
    pub php: Option<PhpIndex>,
}

impl DeclaredAnalyzer for PrimaryOrderAnalyzer {
    const INSPECTION: InspectionSpec = InspectionSpec {
        id: "shopware.order",
        description: "Reads of the first or last delivery or transaction of an order in PHP, storefront and Administration code, where the order names its primary one.",
        domain: "shopware.dal",
        scope: InspectionScope::Framework,
        languages: &[
            LanguageId::Php,
            LanguageId::Twig,
            LanguageId::JavaScript,
            LanguageId::Vue,
        ],
        source: "shopware-lsp",
        codes: &[],
    };
    const RULES: &'static [RuleSpec] = &[RuleSpec::info(
        PRIMARY,
        "Read `primaryOrderDelivery` or `primaryOrderTransaction` of the order, and load the association in the criteria. The quick fix replaces the first delivery and the last transaction, but does not change the criteria.",
    )
    .exceptions(
        "Reported when the installed Shopware has these associations (6.7.1). PHP needs a value of the type OrderEntity; Twig and JavaScript a variable or property named `order`. The first transaction has no quick fix: it is the oldest payment attempt, not the current one. Shown as a hint without a fix in an extension that supports versions before 6.7.1. Code below a check of the v6.8.0.0 feature flag, and fallbacks behind the primary reference, are not reported.",
    )];
}

#[derive(Clone, Copy, PartialEq)]
enum Pick {
    First,
    Last,
}

#[derive(Clone, Copy)]
enum Reference {
    Delivery,
    /// The first transaction is another one than the primary.
    Transaction(Pick),
}

impl Reference {
    fn new(collection: &str, pick: Pick) -> Option<Self> {
        match (collection, pick) {
            ("deliveries", Pick::First) => Some(Self::Delivery),
            ("transactions", pick) => Some(Self::Transaction(pick)),
            _ => None,
        }
    }

    fn property(self) -> &'static str {
        match self {
            Self::Delivery => "primaryOrderDelivery",
            Self::Transaction(_) => "primaryOrderTransaction",
        }
    }

    fn message(self) -> String {
        let reason = match self {
            Self::Delivery => "An order can have several deliveries. Read the main one from",
            Self::Transaction(Pick::Last) => {
                "An order can have several transactions. Read the current one from"
            }
            Self::Transaction(Pick::First) => {
                "The first transaction is the oldest payment attempt. Read the current one from"
            }
        };
        format!(
            "{reason} '{}' and load that association in the criteria.",
            self.property()
        )
    }
}

fn candidate(document: &TextDocument) -> bool {
    let source = document.source();
    match document.language {
        Some(LanguageId::Php) => {
            source.contains("getDeliveries") || source.contains("getTransactions")
        }
        Some(LanguageId::Twig | LanguageId::JavaScript | LanguageId::Vue) => {
            source.contains("order")
                && (source.contains("deliveries") || source.contains("transactions"))
        }
        _ => false,
    }
}

impl ProblemAnalyzer for PrimaryOrderAnalyzer {
    fn input_revision(&self, document: &TextDocument) -> Option<u64> {
        if !candidate(document) {
            return Some(0);
        }
        let mut revision = self.criteria.catalog.input_revision()?;
        if document.language == Some(LanguageId::Php) {
            revision = revision.wrapping_add(crate::diagnostics::inputs(&self.php));
        }
        Some(revision)
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        if !candidate(document) {
            return Ok(Vec::new());
        }
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        let php = document.language == Some(LanguageId::Php);
        let reads = if php {
            self.php_reads(document, &root)?
        } else {
            property_reads(&root, document.language == Some(LanguageId::Twig))
        };
        if reads.is_empty() || !self.available(ctx) {
            return Ok(Vec::new());
        }
        ctx.check()?;
        let minimum = self.criteria.versions.minimum_for_uri(&document.uri);
        let supported = !minimum.known || minimum.at_least(ADDED.0, ADDED.1, ADDED.2);
        let source = document.source();
        Ok(reads
            .into_iter()
            .filter(|(range, _)| !is_fallback(source, *range))
            .map(|(range, reference)| {
                let mut problem = Problem {
                    id: PRIMARY.into(),
                    range,
                    message: reference.message(),
                    severity: Some(if supported {
                        DiagnosticSeverity::INFORMATION
                    } else {
                        DiagnosticSeverity::HINT
                    }),
                    source: "shopware-lsp".to_owned(),
                    ..Problem::default()
                };
                if supported && !matches!(reference, Reference::Transaction(Pick::First)) {
                    let property = reference.property();
                    let replacement = if php {
                        format!("getP{}()", &property[1..])
                    } else {
                        property.to_owned()
                    };
                    problem.fixes.push(rewrite_node_fix(
                        format!("Replace with '{replacement}'"),
                        &source[range],
                        replacement,
                        // The criteria may not load the association.
                        false,
                    ));
                }
                problem
            })
            .collect())
    }
}

type Reads = Vec<(TextRange, Reference)>;

impl PrimaryOrderAnalyzer {
    fn available(&self, ctx: &Context) -> bool {
        self.criteria.catalog.snapshot(ctx).is_some_and(|catalog| {
            catalog.definitions.iter().any(|definition| {
                definition.name == "order"
                    && definition
                        .fields
                        .iter()
                        .any(|field| field.name == "primaryOrderTransaction")
            })
        })
    }

    fn php_reads(
        &self,
        document: &Arc<TextDocument>,
        root: &SyntaxNode,
    ) -> Result<Reads, BoxError> {
        let Some(index) = &self.php else {
            return Ok(Vec::new());
        };
        let calls: Vec<_> = php::nodes(root, &[PHP_MEMBER_CALL])
            .into_iter()
            .filter_map(|call| php_read(&call))
            .collect();
        if calls.is_empty() {
            return Ok(Vec::new());
        }
        let Some(analysis) = swlsp_lsp_phpanalysis::for_document(index, document)? else {
            return Ok(Vec::new());
        };
        Ok(calls
            .into_iter()
            .filter(|(order, ..)| {
                is_order(
                    &analysis.document.type_of(order).ty,
                    analysis.snapshot.as_ref(),
                )
            })
            .map(|(_, range, reference)| (range, reference))
            .collect())
    }
}

/// The order, the range behind it, and what `$order->getDeliveries()->first()`
/// reads.
fn php_read(call: &SyntaxNode) -> Option<(SyntaxNode, TextRange, Reference)> {
    let pick = match php::call_method_name(call).to_ascii_lowercase().as_str() {
        "first" => Pick::First,
        "last" => Pick::Last,
        _ => return None,
    };
    let inner = php::call_receiver(call).filter(|inner| inner.kind() == PHP_MEMBER_CALL)?;
    let collection = match php::call_method_name(&inner).to_ascii_lowercase().as_str() {
        "getdeliveries" => "deliveries",
        "gettransactions" => "transactions",
        _ => return None,
    };
    let name = swlsp_ide_php_support::diagnostics::call_target_name(&inner)?;
    if below_feature_check(call, &[PHP_IF_STATEMENT, PHP_TERNARY_EXPRESSION]) {
        return None;
    }
    Some((
        php::call_receiver(&inner)?,
        TextRange::new(
            name.range_trimmed_trivia().start(),
            call.range_trimmed_trivia().end(),
        ),
        Reference::new(collection, pick)?,
    ))
}

/// Whether the value is an order or null, and not for example a cart.
fn is_order(ty: &Type, snapshot: &Snapshot) -> bool {
    match ty.kind() {
        TypeKind::Object => snapshot.is_subtype_of(ty.name(), ORDER_ENTITY),
        TypeKind::Union => {
            let mut members = ty
                .arguments()
                .iter()
                .filter(|member| member.kind() != TypeKind::Null)
                .peekable();
            members.peek().is_some() && members.all(|member| is_order(member, snapshot))
        }
        _ => false,
    }
}

/// Reads such as `order.deliveries.first()`. Expressions in the attributes of
/// Administration templates have no syntax tree of their own, so this compares
/// the tokens.
fn property_reads(root: &SyntaxNode, twig: bool) -> Reads {
    let tokens: Vec<_> = root
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia() && !token.text().trim().is_empty())
        .collect();
    let text = |index: usize| tokens.get(index).map_or("", |token| token.text().trim());
    let mut reads = Vec::new();
    for index in 0..tokens.len() {
        if text(index) != "order" {
            continue;
        }
        let Some(collection) = after_dot(&text, index + 1) else {
            continue;
        };
        let name = text(collection);
        if !matches!(name, "deliveries" | "transactions") {
            continue;
        }
        let Some((pick, end)) = pick(&text, collection, twig) else {
            continue;
        };
        let Some(reference) = Reference::new(name, pick) else {
            continue;
        };
        let assigned = text(end + 1) == "=";
        let ignored = tokens[index].parent().is_none_or(|parent| {
            parent
                .ancestors()
                .any(|node| twig && matches!(node.kind(), TWIG_COMMENT | HTML_COMMENT))
                || twig
                    && (parent.kind() == HTML_TEXT
                        || below_feature_check(&parent, &[TWIG_IF, TWIG_CONDITIONAL_EXPRESSION]))
                || !twig && below_js_feature_check(&parent)
        });
        if !assigned && !ignored {
            reads.push((
                TextRange::new(
                    tokens[collection].text_range().start(),
                    tokens[end].text_range().end(),
                ),
                reference,
            ));
        }
    }
    reads
}

/// The index behind `.` or `?.`.
fn after_dot<'a>(text: &impl Fn(usize) -> &'a str, index: usize) -> Option<usize> {
    match (text(index), text(index + 1)) {
        ("." | "?.", _) => Some(index + 1),
        ("?", ".") => Some(index + 2),
        _ => None,
    }
}

/// What is read from the collection at `collection`, with the last token of
/// the read.
fn pick<'a>(
    text: &impl Fn(usize) -> &'a str,
    collection: usize,
    twig: bool,
) -> Option<(Pick, usize)> {
    let named = |index: usize| match text(index) {
        "first" => Some(Pick::First),
        "last" => Some(Pick::Last),
        _ => None,
    };
    if text(collection + 1) == "|" {
        return named(collection + 2).map(|pick| (pick, collection + 2));
    }
    let member = after_dot(text, collection + 1);
    if let Some(member) = member
        && let Some(pick) = named(member)
    {
        return match (text(member + 1), text(member + 2)) {
            ("(", ")") => Some((pick, member + 2)),
            ("(", _) => None,
            _ => twig.then_some((pick, member)),
        };
    }
    if let Some(member) = member
        && text(member) == "at"
        && text(member + 1) == "("
    {
        let close = (member + 2..member + 5).find(|index| text(*index) == ")")?;
        let position: String = (member + 2..close).map(text).collect();
        return match position.as_str() {
            "0" => Some((Pick::First, close)),
            "-1" => Some((Pick::Last, close)),
            _ => None,
        };
    }
    // `[0]`, `?.[0]`, `[order.transactions.length - 1]`
    let open = member.unwrap_or(collection + 1);
    if text(open) != "[" {
        return None;
    }
    let close = (open + 1..open + 16).find(|index| text(*index) == "]")?;
    if close == open + 2 && text(open + 1) == "0" {
        return Some((Pick::First, close));
    }
    (close > open + 5
        && text(close - 1) == "1"
        && text(close - 2) == "-"
        && text(close - 3) == "length"
        && text(close - 5) == text(collection))
    .then_some((Pick::Last, close))
}

/// Whether a condition around the node asks for the feature flag of 6.8.
fn below_feature_check(node: &SyntaxNode, conditions: &[Kind]) -> bool {
    node.ancestors().any(|ancestor| {
        conditions.contains(&ancestor.kind()) && {
            let text = ancestor.text().to_string();
            let before = usize::from(node.text_range().start() - ancestor.text_range().start());
            text[..before].contains(FLAG)
        }
    })
}

/// The same for `if (Shopware.Feature.isActive('v6.8.0.0')) {} else {}`, where
/// the condition is a sibling of the branches.
fn below_js_feature_check(node: &SyntaxNode) -> bool {
    node.ancestors().any(|branch| {
        std::iter::successors(branch.prev_sibling(), SyntaxNode::prev_sibling).any(|sibling| {
            sibling.kind() == JS_PARENTHESIZED && sibling.text().to_string().contains(FLAG)
        })
    })
}

/// Whether the read is only used when the primary reference is empty, as in
/// `order.primaryOrderDelivery ?? order.deliveries.first()`.
fn is_fallback(source: &str, range: TextRange) -> bool {
    let before = &source[..usize::from(range.start())];
    let statement = &before[before
        .rfind([';', '{', '}', '%'])
        .map_or(0, |index| index + 1)..];
    statement.rfind("rimaryOrder").is_some_and(|index| {
        ["??", "||", "?:"]
            .iter()
            .any(|o| statement[index..].contains(o))
    })
}
