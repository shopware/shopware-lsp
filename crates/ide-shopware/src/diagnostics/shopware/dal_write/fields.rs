//! The name and value of each field in a written row. Associated rows that
//! are arrays too are checked against the entity they belong to.
use std::cell::{OnceCell, RefCell};
use std::sync::Arc;

use serde_json::json;
use swlsp_ide::inspections::rewrite_node_fix;
use swlsp_lsp::{BoxError, Context, Problem, RuleSpec, TextDocument};
use swlsp_lsp_phpanalysis::State;
use swlsp_parser_php::{query as php, syntax::*};
use swlsp_php::DocumentTypeExt as _;
use swlsp_php_resolver::NameContext;
use swlsp_php_semantic::SymbolKind;
use swlsp_php_types::{Kind, Type};
use swlsp_shopware::ResolvedVersion;
use swlsp_shopware_dal::{Definition, Field, WriteType, association_target, is_numeric_string};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use super::super::dal_field::{deprecated_problem, deprecation_supported, field_problem};
use super::super::util::{has_errors, warning};
use crate::dal_criteria::check::{DeprecatedField, UnknownField, closest};
use crate::dal_criteria::choices::Checks;
use crate::dal_criteria::php::name_context;
use crate::dal_write::PhpWriter;
use crate::diagnostics::common::unwrap_php_parentheses;

pub(super) const UNKNOWN: RuleSpec = RuleSpec::warning(
    "shopware.dal.unknown-write-field",
    "Use a field or association of the entity named in the warning: Shopware ignores any other key without an error, so its value is lost. The quick fix corrects the key when there is one close match.",
)
.exceptions("Checks rows written as array literals directly in EntityRepository::create(), upsert() and update(), and the associated rows in them. The entity must be known, as for shopware.dal.missing-required-field. Skips computed keys and the names below extensions, which can belong to an extension that is not installed.")
.opt_out("Suppress the warning if the field belongs to an extension that is not installed here, or to another supported Shopware version.");

pub(super) const VALUE: RuleSpec = RuleSpec::warning(
    "shopware.dal.invalid-write-value",
    "Pass a value of the type named in the warning: Shopware rejects the write, for example when a boolean field gets 1 or an integer field gets '5'. The quick fix converts such a literal.",
)
.exceptions("Checks boolean, integer, float and text fields and associations. Reports a value only when every type it can have is wrong. Leaves null, values of unknown type, translated fields and fields with their own serializer alone.");

pub(super) const DEPRECATED: RuleSpec = RuleSpec::warning(
    "shopware.dal.deprecated-write-field",
    "Write the replacement named in the warning; without one, remove the field. The quick fix renames the key when the replacement holds the same kind of value.",
)
.exceptions("Reads the Deprecated flag of the entity definitions in the installed Shopware version. Shown as a hint without a fix while the extension supports Shopware versions older than the deprecation, which lack the replacement.");

pub(super) struct Scope<'a> {
    pub document: &'a TextDocument,
    state: Option<Arc<State>>,
    pub choices: RefCell<Checks<'a>>,
    /// The oldest Shopware version the code has to run on.
    minimum: ResolvedVersion,
    names: OnceCell<NameContext>,
}

impl<'a> Scope<'a> {
    pub fn new(writer: &'a PhpWriter, document: &'a TextDocument) -> Result<Self, BoxError> {
        Ok(Self {
            document,
            state: swlsp_lsp_phpanalysis::for_document(&writer.repositories.php, document)?,
            choices: RefCell::new(Checks::new(&writer.catalog.options)),
            minimum: writer.versions.minimum_for_uri(&document.uri),
            names: OnceCell::new(),
        })
    }

    pub fn type_of(&self, value: &SyntaxNode) -> Option<Type> {
        let state = self.state.as_ref()?;
        let ty = state.document.type_of(value).ty;
        if ty.is_unknown() {
            return Some(self.enum_case(state, value).unwrap_or(ty));
        }
        Some(ty)
    }

    /// Inference leaves `Origin::Made` without a type.
    fn enum_case(&self, state: &State, value: &SyntaxNode) -> Option<Type> {
        if value.kind() != PHP_MEMBER_ACCESS {
            return None;
        }
        value.child_token_of_kind(TK_SCOPE_RESOLUTION)?;
        let mut parts = value.children();
        let (class, case) = (parts.next()?, parts.next()?);
        if class.kind() != PHP_NAME || case.kind() != PHP_NAME {
            return None;
        }
        let names = self.names.get_or_init(|| {
            self.document
                .root()
                .map_or_else(Default::default, |root| name_context(&root))
        });
        let class = names.resolve_class(&php::name_value(&class));
        let classes = state.snapshot.class_views(&class);
        let [owner] = classes.as_slice() else {
            return None;
        };
        state
            .snapshot
            .member_views(owner.id(), &php::name_value(&case))
            .iter()
            .any(|member| member.kind() == SymbolKind::EnumCase)
            .then(|| Type::named(&class, Vec::new()))
    }
}

/// Returns the corrections offered for misspelled keys of this row.
pub(super) fn check_row<'d>(
    ctx: &Context,
    scope: &Scope<'d>,
    definitions: &'d [Definition],
    definition: &'d Definition,
    row: &SyntaxNode,
    problems: &mut Vec<Problem>,
) -> Result<Vec<String>, BoxError> {
    ctx.check()?;
    let fields = literal_fields(row);
    let mut corrections = Vec::new();
    for (key, name, value) in &fields {
        if name == "extensions" {
            // Shopware merges these fields into the row.
            if value.kind() == PHP_ARRAY {
                for (key, name, value) in literal_fields(value) {
                    if let Some(field) = definition.fields.iter().find(|f| f.name == name) {
                        check_field(
                            ctx,
                            scope,
                            definitions,
                            (definition, field),
                            (&key, &value),
                            |_| false,
                            problems,
                        )?;
                    }
                }
            }
            continue;
        }
        let supplied = |name: &str| fields.iter().any(|(_, other, _)| other == name);
        if let Some(field) = definition.fields.iter().find(|f| f.name == *name) {
            check_field(
                ctx,
                scope,
                definitions,
                (definition, field),
                (key, value),
                supplied,
                problems,
            )?;
        } else if !is_version(definition, name) {
            let candidates = definition
                .fields
                .iter()
                .filter(|field| !field.runtime && !field.computed && !supplied(&field.name))
                .map(|field| field.name.as_str());
            let suggestion = closest(name, candidates).map(str::to_owned);
            corrections.extend(suggestion.clone());
            problems.push(field_problem(
                UNKNOWN.code,
                UnknownField {
                    entity: definition.name.clone(),
                    name: name.clone(),
                    range: php::string_content_range(key),
                    association: false,
                    suggestion,
                },
            ));
        }
    }
    Ok(corrections)
}

/// The entries with a literal key: the key, its text and the value.
fn literal_fields(row: &SyntaxNode) -> Vec<(SyntaxNode, String, SyntaxNode)> {
    php::array_items(row)
        .iter()
        .filter_map(|item| {
            let key = php::array_item_key(item).filter(|key| key.kind() == PHP_STRING)?;
            let name = php::string_value(&key);
            let value = unwrap_php_parentheses(&php::array_item_value(item)?);
            (!name.is_empty() && !name.contains(['$', '\\'])).then_some((key, name, value))
        })
        .collect()
}

/// Version fields are indexed apart from the others, and the entity a row is
/// nested in can add its own.
fn is_version(definition: &Definition, name: &str) -> bool {
    name == "versionId"
        || (name.ends_with("VersionId") && !definition.reference_versions.is_empty())
}

fn check_field<'d>(
    ctx: &Context,
    scope: &Scope<'d>,
    definitions: &'d [Definition],
    (definition, field): (&'d Definition, &'d Field),
    (key, value): (&SyntaxNode, &SyntaxNode),
    supplied: impl Fn(&str) -> bool,
    problems: &mut Vec<Problem>,
) -> Result<(), BoxError> {
    if let Some(deprecation) = &field.deprecated {
        problems.push(deprecated_problem(
            DEPRECATED.code,
            DeprecatedField {
                entity: definition.name.clone(),
                name: field.name.clone(),
                range: php::string_content_range(key),
                association: field.association,
                deprecation: deprecation.as_ref().clone(),
                replacement: definition
                    .equivalent_replacement(field)
                    .map(|other| other.name.clone())
                    .filter(|name| !supplied(name)),
            },
            deprecation_supported(&scope.minimum, deprecation),
        ));
    }
    if let Some(problem) = super::choice::check(ctx, scope, definition, field, value) {
        problems.push(problem);
        return Ok(());
    }
    let Some(kind) = field.write_type() else {
        return Ok(());
    };
    if let Some(problem) = check_value(ctx, scope, definition, field, kind, value) {
        problems.push(problem);
        return Ok(());
    }
    if value.kind() != PHP_ARRAY {
        return Ok(());
    }
    let Some(target) = association_target(definitions, field) else {
        return Ok(());
    };
    if kind == WriteType::ToOne {
        check_row(ctx, scope, definitions, target, value, problems)?;
        return Ok(());
    }
    for row in rows(value) {
        if row.kind() == PHP_ARRAY {
            check_row(ctx, scope, definitions, target, &row, problems)?;
        } else if let Some(problem) = mismatch(
            scope,
            definition,
            field,
            WriteType::ToOne,
            "an array for each associated row",
            &row,
        ) {
            problems.push(problem);
        }
    }
    Ok(())
}

/// The values of a collection. Its keys are free, translations use locales.
fn rows(collection: &SyntaxNode) -> impl Iterator<Item = SyntaxNode> {
    php::array_items(collection)
        .into_iter()
        .filter(|item| item.child_token_of_kind(TK_ELLIPSIS).is_none())
        .filter_map(|item| Some(unwrap_php_parentheses(&php::array_item_value(&item)?)))
}

fn check_value<'d>(
    ctx: &Context,
    scope: &Scope<'d>,
    definition: &Definition,
    field: &'d Field,
    kind: WriteType,
    value: &SyntaxNode,
) -> Option<Problem> {
    if kind == WriteType::ToOne && value.kind() == PHP_ARRAY {
        // ManyToOneAssociationFieldSerializer requires string keys.
        let list = php::array_items(value).iter().any(|item| {
            php::array_item_key(item).is_none() && item.child_token_of_kind(TK_ELLIPSIS).is_none()
        });
        return (list && field.type_ != "OneToOneAssociationField")
            .then(|| problem(definition, field, kind.expected(), "a list", value));
    }
    let mut issue = mismatch(scope, definition, field, kind, kind.expected(), value)?;
    let range = value.range_trimmed_trivia();
    if matches!(value.kind(), PHP_STRING | PHP_NUMBER)
        && let Some(text) = scope
            .document
            .source()
            .get(usize::from(range.start())..usize::from(range.end()))
        && let Some(literal) = replacement(kind, value, text)
        && scope
            .choices
            .borrow_mut()
            .allowed(ctx, field)
            .is_none_or(|set| set.allows_integer_text(&literal))
    {
        issue.fixes.push(rewrite_node_fix(
            format!("Use {literal}"),
            text,
            literal,
            false,
        ));
    }
    Some(issue)
}

fn replacement(kind: WriteType, value: &SyntaxNode, text: &str) -> Option<String> {
    let content = (value.kind() == PHP_STRING).then(|| php::string_value(value));
    match (kind, content.as_deref()) {
        (WriteType::Boolean, None) if text == "1" => Some("true".to_owned()),
        (WriteType::Boolean, None) if text == "0" => Some("false".to_owned()),
        (WriteType::Boolean, Some("true" | "1")) => Some("true".to_owned()),
        (WriteType::Boolean, Some("false" | "0")) => Some("false".to_owned()),
        (WriteType::Integer, Some(content)) => content
            .parse::<i64>()
            .ok()
            .map(|number| number.to_string())
            .filter(|number| number == content),
        _ => None,
    }
}

/// A problem when no type the value can have is accepted.
fn mismatch(
    scope: &Scope,
    definition: &Definition,
    field: &Field,
    kind: WriteType,
    expected: &str,
    value: &SyntaxNode,
) -> Option<Problem> {
    if has_errors(scope.document, value.text_range()) {
        return None;
    }
    let ty = scope.type_of(value)?;
    let actual = rejected(kind, &ty)?;
    Some(problem(definition, field, expected, actual, value))
}

fn problem(
    definition: &Definition,
    field: &Field,
    expected: &str,
    actual: &str,
    value: &SyntaxNode,
) -> Problem {
    let mut problem = warning(
        VALUE.code,
        value.range_trimmed_trivia(),
        format!(
            "Field '{}.{}' expects {expected}, got {actual}.",
            definition.name, field.name
        ),
    );
    problem.payload = Some(json!({
        "entity": definition.name, "field": field.name, "expected": expected, "actual": actual,
    }));
    problem
}

/// Describes the type when the serializer certainly rejects it. Null can be
/// valid: that depends on the flags and defaults of the field.
fn rejected(kind: WriteType, ty: &Type) -> Option<&'static str> {
    use WriteType::*;
    let actual = match ty.kind() {
        Kind::Union => {
            let mut actual = None;
            for part in ty.arguments() {
                if part.kind() != Kind::Null {
                    actual = Some(rejected(kind, part)?);
                }
            }
            return actual;
        }
        Kind::Bool | Kind::True | Kind::False if kind != Boolean => "a boolean",
        Kind::Int | Kind::LiteralInt if !matches!(kind, Integer | Numeric) => "an integer",
        Kind::Float | Kind::LiteralFloat if kind != Numeric => "a float",
        Kind::LiteralString if kind == Numeric && is_numeric_string(ty.name()) => return None,
        // Most strings in a variable are only known to be strings.
        Kind::String | Kind::ClassString if kind == Numeric => return None,
        Kind::String | Kind::ClassString | Kind::LiteralString if kind != String => "a string",
        Kind::Object if !ty.name().is_empty() => "an object",
        Kind::Array | Kind::NonEmptyArray | Kind::List | Kind::NonEmptyList | Kind::ArrayShape
            if !matches!(kind, ToOne | ToMany) =>
        {
            "an array"
        }
        _ => return None,
    };
    Some(actual)
}
