//! Inferred types on callback parameters without a native type.

use swlsp_lsp::{Context, ProviderResult, TextDocument};
use swlsp_lsp_phpanalysis::State;
use swlsp_lsp_protocol::{InlayHint, InlayHintKind, InlayHintLabel};
use swlsp_parser_php::{query, syntax::*};
use swlsp_php::DocumentTypeExt as _;
use swlsp_php_resolver::{Argument, MemberResolver, resolve_signature};
use swlsp_php_semantic::{Document, Parameter, Reference, Symbol, SymbolKind};
use swlsp_php_types::{CallableParameter, Kind, ShapeField, Type, contains_template, substitute};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};

// Only signatures with generic callbacks need another lookup. Use the
// resolver's receiver and call-site bindings, including named arguments.
pub(super) fn specialize(
    state: &State,
    call: &SyntaxNode,
    reference: &Reference,
    target: &Symbol,
) -> Option<Vec<Parameter>> {
    if !has_generic_callback_param(&target.parameters) {
        return None;
    }
    let mut specialized = None;
    if target.kind == SymbolKind::Method
        && let Some(receiver) = method_receiver(state, call, reference)
        && let Some(member) = MemberResolver::new(&state.snapshot)
            .methods(&receiver, &target.name)
            .into_iter()
            .find(|m| m.symbol.id == target.id)
    {
        specialized = Some(member.symbol);
    }
    let current = specialized.as_ref().unwrap_or(target);
    if !has_generic_callback_param(&current.parameters) || current.templates().is_empty() {
        return specialized.map(|symbol| symbol.parameters);
    }
    let mut arguments = Vec::new();
    let mut unpacked = false;
    for arg in query::arguments(call) {
        if query::is_placeholder_argument(&arg) {
            continue;
        }
        if arg.child_token_of_kind(TK_ELLIPSIS).is_some() {
            unpacked = true;
            continue;
        }
        if unpacked && arg.kind() != PHP_NAMED_ARGUMENT {
            continue;
        }
        let ty = arg
            .children()
            .last()
            .map_or(Type::UNKNOWN, |expr| state.document.type_of(&expr).ty);
        arguments.push(Argument::named(&query::argument_name(&arg), ty));
    }
    let symbol = specialized.unwrap_or_else(|| target.clone());
    let resolved = resolve_signature(state.snapshot.relations(), symbol, &arguments);
    let mut parameters = resolved.symbol.parameters;
    if !resolved.templates.is_empty() {
        for param in &mut parameters {
            param.ty = substitute(&param.ty, &resolved.templates);
            param.doc_type = substitute(&param.doc_type, &resolved.templates);
        }
    }
    Some(parameters)
}

fn has_generic_callback_param(parameters: &[Parameter]) -> bool {
    parameters
        .iter()
        .any(|p| has_generic_callable(&p.ty) || has_generic_callable(&p.doc_type))
}

fn has_generic_callable(ty: &Type) -> bool {
    match ty.kind() {
        Kind::Callable => contains_template(ty),
        Kind::Union => ty
            .arguments()
            .iter()
            .any(|member| member.kind() == Kind::Callable && contains_template(member)),
        _ => false,
    }
}

fn method_receiver(state: &State, call: &SyntaxNode, reference: &Reference) -> Option<Type> {
    if !reference.receiver.is_unknown() {
        return Some(reference.receiver.clone());
    }
    if call.kind() != PHP_OBJECT_CREATION {
        return None;
    }
    let mut receiver = state.document.type_of(call).ty;
    if receiver.kind() != Kind::Object || receiver.name().is_empty() {
        return None;
    }
    // Incomplete generic constructor calls keep the raw class name without type
    // arguments. Bind symbolic class templates so `MemberResolver` preserves
    // them for call-site inference instead of substituting defaults early.
    if receiver.arguments().is_empty() {
        let mut symbolic = None;
        state
            .snapshot
            .visit_class_views(receiver.name(), |class_view| {
                let class = class_view.materialize();
                let templates = class.templates();
                if !templates.is_empty() {
                    symbolic = Some(Type::named(
                        &class.fully_qualified,
                        templates
                            .iter()
                            .map(|template| Type::template(&template.name))
                            .collect(),
                    ));
                }
                false
            });
        if let Some(symbolic) = symbolic {
            receiver = symbolic;
        }
    }
    Some(receiver)
}

pub(super) fn expected_parameter_type(
    expected: &Parameter,
    index: usize,
    variadic: bool,
) -> Option<Type> {
    callable_parameter_type(&expected.ty, index, variadic)
        .or_else(|| callable_parameter_type(&expected.doc_type, index, variadic))
}

fn callable_parameter_type(ty: &Type, index: usize, variadic: bool) -> Option<Type> {
    match ty.kind() {
        Kind::Callable => single_callable_parameter(ty, index, variadic),
        Kind::Union => {
            let mut types = Vec::new();
            for member in ty.arguments() {
                if member.kind() == Kind::Object
                    && member
                        .name()
                        .trim_start_matches('\\')
                        .eq_ignore_ascii_case("closure")
                {
                    return None;
                }
                if member.kind() == Kind::Callable {
                    types.push(single_callable_parameter(member, index, variadic)?);
                }
            }
            match types.len() {
                0 => None,
                1 => types.pop(),
                _ => Some(Type::union(types)),
            }
        }
        _ => None,
    }
}

fn single_callable_parameter(callable: &Type, index: usize, variadic: bool) -> Option<Type> {
    let params = callable.parameters();
    if params.is_empty() {
        return None;
    }
    if variadic {
        let Some(remaining) = params.get(index..) else {
            return params
                .last()
                .filter(|p| p.variadic && !p.ty.is_unknown())
                .map(|p| p.ty.clone());
        };
        if remaining.is_empty() {
            return params
                .last()
                .filter(|p| p.variadic && !p.ty.is_unknown())
                .map(|p| p.ty.clone());
        }
        if remaining.iter().any(|p| p.ty.is_unknown()) {
            return None;
        }
        return if remaining.len() == 1 {
            Some(remaining[0].ty.clone())
        } else {
            Some(Type::union(remaining.iter().map(|p| p.ty.clone())))
        };
    }
    let param = params
        .get(index)
        .or_else(|| params.last().filter(|p| p.variadic))?;
    (!param.ty.is_unknown()).then(|| param.ty.clone())
}

pub(super) fn append(
    ctx: &Context,
    doc: &TextDocument,
    document: &Document,
    visible: TextRange,
    closure: &SyntaxNode,
    mut expected: impl FnMut(usize, bool) -> Option<Type>,
    hints: &mut Vec<InlayHint>,
) -> ProviderResult<()> {
    for (index, parameter) in query::parameters(closure).enumerate() {
        if (index & 0xff) == 0 {
            ctx.check()?;
        }
        if !query::parameter_type(&parameter).is_empty() {
            continue;
        }
        let Some(variable) = parameter.child_node_of_kind(PHP_VARIABLE) else {
            continue;
        };
        let offset = parameter
            .child_token_of_kinds(&[TK_AMPERSAND, TK_ELLIPSIS])
            .map_or_else(
                || variable.range_trimmed_trivia().start(),
                |token| token.text_range().start(),
            );
        if !visible.contains(offset) {
            continue;
        }
        let inferred = document.type_of(&parameter).ty;
        let ty = if inferred.is_unknown() {
            let variadic = parameter.child_token_of_kind(TK_ELLIPSIS).is_some();
            let Some(ty) = expected(index, variadic) else {
                continue;
            };
            ty
        } else {
            inferred
        };
        let Some((label, tooltip)) = type_label(&ty) else {
            continue;
        };
        hints.push(InlayHint {
            position: super::position(doc, offset.into()),
            label: InlayHintLabel::String(label),
            kind: Some(InlayHintKind::TYPE),
            tooltip,
            padding_right: true,
            ..Default::default()
        });
    }
    Ok(())
}

fn type_label(ty: &Type) -> Option<(String, String)> {
    if matches!(
        ty.kind(),
        Kind::Unknown | Kind::Mixed | Kind::Never | Kind::Error | Kind::Void
    ) || contains_template(ty)
    {
        return None;
    }
    // A literal array often gives a callback a long union of individual
    // values. Display the corresponding scalar types in the editor, and
    // shorten namespaces inline with the full type in the tooltip.
    let full = widen_literals(ty);
    let full_label = full.to_string();
    let short_label = shorten_names(&full).to_string();
    let tooltip = if short_label == full_label {
        String::new()
    } else {
        full_label
    };
    Some((short_label, tooltip))
}

fn widen_literals(ty: &Type) -> Type {
    match ty.kind() {
        Kind::LiteralInt => Type::INT,
        Kind::LiteralFloat => Type::FLOAT,
        Kind::LiteralString => Type::STRING,
        Kind::True | Kind::False => Type::BOOL,
        _ => map_composite(ty, &widen_literals),
    }
}

fn shorten_names(ty: &Type) -> Type {
    if ty.kind() == Kind::Object && !ty.name().is_empty() {
        let short = ty.name().rsplit('\\').next().unwrap_or(ty.name());
        let args = ty.arguments().iter().map(shorten_names).collect();
        let shortened = Type::named(short, args);
        return if shortened.is_unknown() {
            ty.clone()
        } else {
            shortened
        };
    }
    map_composite(ty, &shorten_names)
}

fn map_composite(ty: &Type, map: &impl Fn(&Type) -> Type) -> Type {
    match ty.kind() {
        Kind::Union => Type::union(ty.arguments().iter().map(map)),
        Kind::Intersection => Type::intersection(ty.arguments().iter().map(map)),
        Kind::List => Type::list(map(&ty.argument(0))),
        Kind::NonEmptyList => Type::non_empty_list(map(&ty.argument(0))),
        Kind::Array => Type::array(map(&ty.argument(0)), map(&ty.argument(1))),
        Kind::NonEmptyArray => Type::non_empty_array(map(&ty.argument(0)), map(&ty.argument(1))),
        Kind::Iterable => Type::iterable(map(&ty.argument(0)), map(&ty.argument(1))),
        Kind::Object if !ty.arguments().is_empty() => {
            Type::named(ty.name(), ty.arguments().iter().map(map).collect())
        }
        Kind::SelfType if !ty.arguments().is_empty() => {
            Type::self_type(ty.arguments().iter().map(map).collect())
        }
        Kind::Static if !ty.arguments().is_empty() => {
            Type::static_type(ty.arguments().iter().map(map).collect())
        }
        Kind::Parent if !ty.arguments().is_empty() => {
            Type::parent_type(ty.arguments().iter().map(map).collect())
        }
        Kind::ClassString if !ty.arguments().is_empty() => Type::class_string(map(&ty.argument(0))),
        Kind::Callable if !ty.parameters().is_empty() || ty.result().kind() != Kind::Mixed => {
            let params = ty
                .parameters()
                .iter()
                .map(|p| CallableParameter {
                    ty: map(&p.ty),
                    ..p.clone()
                })
                .collect();
            Type::callable(params, map(ty.result()))
        }
        Kind::ArrayShape => Type::array_shape(
            ty.fields()
                .iter()
                .map(|f| ShapeField {
                    ty: map(&f.ty),
                    ..f.clone()
                })
                .collect(),
            ty.is_open_shape(),
        ),
        Kind::ObjectShape => Type::object_shape(
            ty.fields()
                .iter()
                .map(|f| ShapeField {
                    ty: map(&f.ty),
                    ..f.clone()
                })
                .collect(),
            ty.is_open_shape(),
        ),
        Kind::Conditional if ty.argument_count() == 4 => Type::conditional(
            map(&ty.argument(0)),
            map(&ty.argument(1)),
            map(&ty.argument(2)),
            map(&ty.argument(3)),
        ),
        _ => ty.clone(),
    }
}
