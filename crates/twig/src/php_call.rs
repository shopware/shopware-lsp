//! Validates the PHP method call behind a Twig attribute access.
//!
//! `{{ product.price(context) }}` and `{{ product.price }}` both end in a PHP
//! call when `price` resolves to a method: Twig tries `price()`,
//! `getPrice()`, `isPrice()` and `hasPrice()` in that order and passes the
//! arguments on. The call is only judged when the receiver's class is known
//! and has no magic `__call`; arguments of unknown type match anything.

use std::collections::HashMap;

use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax::*;
use swlsp_php_resolver::{Argument, MemberResolver, ResolvedMember, resolve_signature};
use swlsp_php_semantic::{Flags, Parameter, Snapshot, Symbol, SymbolKind};
use swlsp_php_types::{Kind as TypeKind, Relations, Type, substitute};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt as _};
use swlsp_textutil::{eq_ignore_case, lowercase};

use crate::accessor_member_name_node;
use crate::macros::direct_child;
use crate::php_access::{PhpAccessResolver, first_twig_child};

/// What is wrong with a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhpCallProblemKind {
    /// The arguments match no method Twig would call.
    Arguments,
    /// `name()` is written with parentheses, which makes Twig look for a
    /// method only, but the class has just a property of that name.
    NotCallable,
}

/// An invalid PHP call in a Twig template.
#[derive(Clone, Debug)]
pub struct PhpCallProblem {
    pub kind: PhpCallProblemKind,
    /// The member name in the template.
    pub name_node: SyntaxNode,
    pub message: String,
}

/// A Twig argument as far as its type is known.
enum Passed {
    /// A value whose type is not known well enough to judge.
    Unknown,
    /// A string, number or boolean. Compiled templates do not declare
    /// strict types, so PHP converts between scalars: it only fails for a
    /// parameter that accepts no scalar at all.
    Scalar,
    Typed(Type),
}

impl PhpAccessResolver<'_> {
    /// The problem with the PHP call `accessor` makes, if it is certain.
    pub fn inspect_call(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
    ) -> Option<PhpCallProblem> {
        let name_node = accessor_member_name_node(accessor)?;
        let name = name_node.text_string().trim().to_owned();
        let receiver = self.accessor_receiver_type(template_path, root, accessor);
        let snapshot = self.snapshot();
        if !callable_receiver(snapshot, &receiver) {
            return None;
        }
        let arguments =
            accessor_call(accessor).and_then(|call| direct_child(&call, TWIG_ARGUMENTS));
        let lookup = self.php_members(&receiver, &name);
        let members = &lookup.members;
        if members.is_empty() {
            // `twig.member.missing` reports members that do not exist.
            return None;
        }
        let methods = twig_called_methods(members, &name);
        let Some(arguments) = arguments else {
            // Without parentheses a property or constant wins and nothing
            // is called.
            let only_methods = members
                .iter()
                .all(|member| member.symbol.kind == SymbolKind::Method);
            if !only_methods || !self.plain_object(&receiver) {
                return None;
            }
            return self.arguments_problem(name_node, &receiver, &methods, &[]);
        };
        if methods.is_empty() {
            return Some(PhpCallProblem {
                kind: PhpCallProblemKind::NotCallable,
                message: format!(
                    "'{name}' is a property of {}, not a method: with parentheses Twig only \
                     calls a method",
                    receiver.text()
                ),
                name_node,
            });
        }
        let passed = self.passed_arguments(template_path, root, &arguments)?;
        self.arguments_problem(name_node, &receiver, &methods, &passed)
    }

    /// Can a rewrite move this attribute to another receiver without
    /// changing its arguments? Check both signatures, including an implicit
    /// no-argument call via Twig's getter shorthand.
    pub(crate) fn can_forward_call(
        &self,
        path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
        source: (&Type, &ResolvedMember),
        target: (&Type, &ResolvedMember),
    ) -> bool {
        let methods = [source, target];
        if methods
            .iter()
            .any(|(_, m)| m.symbol.flags.has(Flags::GENERATED_STUB))
        {
            return false;
        }
        let passed = if let Some(call) = accessor_call(accessor) {
            let Some(args) = direct_child(&call, TWIG_ARGUMENTS) else {
                return false;
            };
            if args.child_token_of_kind(TK_CLOSE_PARENTHESIS).is_none()
                || args.descendants().any(|node| node.kind() == ERROR)
            {
                return false;
            }
            let Some(passed) = self.passed_arguments(path, root, &args) else {
                return false;
            };
            passed
        } else {
            Vec::new()
        };
        if passed.is_empty() {
            return methods.iter().all(|(_, m)| {
                m.symbol
                    .parameters
                    .iter()
                    .all(|p| p.optional || p.flags.has(Flags::VARIADIC))
            });
        }
        let mismatch_for = self.signature_checker(&passed);
        methods.iter().all(|(receiver, method)| {
            can_forward_arguments(&method.symbol.parameters, &passed)
                && mismatch_for(receiver, method).is_none()
        })
    }

    /// Without parentheses `value.name` reads an array key or a collection
    /// element before it calls anything, so only plain objects are judged.
    fn plain_object(&self, receiver: &Type) -> bool {
        let snapshot = self.snapshot();
        object_names(receiver).iter().all(|name| {
            ![
                "ArrayAccess",
                "Traversable",
                "Iterator",
                "IteratorAggregate",
            ]
            .iter()
            .any(|collection| snapshot.is_subtype_of(name, collection))
        })
    }

    /// `None` when an argument makes the call uncertain: a spread or a
    /// named argument.
    fn passed_arguments(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        arguments: &SyntaxNode,
    ) -> Option<Vec<Passed>> {
        let mut passed = Vec::new();
        for argument in twigquery::list_items(arguments) {
            if argument.kind() != TWIG_EXPRESSION {
                return None;
            }
            let value = first_twig_child(&argument)?;
            if value.kind() == TWIG_UNARY_EXPRESSION && value.child_of_kind(TK_TRIPLE_DOT).is_some()
            {
                return None;
            }
            passed.push(match value.kind() {
                TWIG_LITERAL_STRING | TWIG_LITERAL_NUMBER | TWIG_LITERAL_BOOLEAN => Passed::Scalar,
                TWIG_LITERAL_NULL => Passed::Typed(Type::NULL),
                // An array of unknown content: it fits every array type.
                TWIG_LITERAL_ARRAY | TWIG_LITERAL_HASH => {
                    Passed::Typed(Type::array(Type::ARRAY_KEY, Type::NEVER))
                }
                _ => self.passed_expression(template_path, root, &value),
            });
        }
        Some(passed)
    }

    fn passed_expression(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        value: &SyntaxNode,
    ) -> Passed {
        let ty = self.expression_type(template_path, root, Some(value));
        match ty.kind() {
            TypeKind::String | TypeKind::Int | TypeKind::Float | TypeKind::Bool => Passed::Scalar,
            // A documented object type is trusted; anything looser (a
            // union, a nullable value, an array of something) is not.
            TypeKind::Object if !ty.name().is_empty() => Passed::Typed(ty),
            _ => Passed::Unknown,
        }
    }

    /// Prepare the arguments once for all candidate methods. A migration
    /// needs both signatures to match, while a diagnostic needs every one to fail.
    fn signature_checker<'a>(
        &'a self,
        passed: &'a [Passed],
    ) -> impl Fn(&Type, &ResolvedMember) -> Option<String> + 'a {
        let snapshot = self.snapshot();
        let relations = Relations {
            hierarchy: Some(&**snapshot),
        };
        let arguments: Vec<Argument> = passed
            .iter()
            .map(|argument| match argument {
                Passed::Typed(ty) => Argument::of(ty.clone()),
                Passed::Unknown | Passed::Scalar => Argument::of(Type::UNKNOWN),
            })
            .collect();
        move |receiver, method| {
            let symbol = resolve_member_special_types(snapshot, method.symbol.clone(), receiver);
            let resolved = resolve_signature(relations, symbol.clone(), &arguments);
            if resolved.compatible {
                scalar_mismatch(relations, snapshot, &symbol, passed)
            } else {
                Some(resolved.mismatch)
            }
        }
    }

    fn arguments_problem(
        &self,
        name_node: SyntaxNode,
        receiver: &Type,
        methods: &[&ResolvedMember],
        passed: &[Passed],
    ) -> Option<PhpCallProblem> {
        let mismatch_for = self.signature_checker(passed);
        let mut mismatches = Vec::new();
        for method in methods {
            // Signatures the stub generator guessed are not evidence.
            if method.symbol.flags.has(Flags::GENERATED_STUB) {
                return None;
            }
            // `None`: one method Twig may call accepts the arguments.
            mismatches.push((method, mismatch_for(receiver, method)?));
        }
        let (method, mismatch) = mismatches.first()?;
        let callable = method.symbol.fully_qualified.trim_start_matches('\\');
        let mut message = format!("No matching signature for {callable}()");
        if mismatches.iter().all(|(_, other)| other == mismatch) && !mismatch.is_empty() {
            message.push_str(": ");
            message.push_str(mismatch);
        }
        Some(PhpCallProblem {
            kind: PhpCallProblemKind::Arguments,
            name_node,
            message,
        })
    }
}

/// The call whose callee is this accessor, excluding calls that merely take it as an argument.
pub(crate) fn accessor_call(accessor: &SyntaxNode) -> Option<SyntaxNode> {
    let operand = accessor
        .parent()
        .filter(|node| node.kind() == TWIG_OPERAND)?;
    let call = operand
        .parent()
        .filter(|node| node.kind() == TWIG_FUNCTION_CALL)?;
    (direct_child(&call, TWIG_OPERAND)? == operand).then_some(call)
}

/// The class names of an object type or a union of them; `null` is
/// ignored (Twig yields nothing for a missing value).
fn object_names(receiver: &Type) -> Vec<String> {
    match receiver.kind() {
        TypeKind::Object => vec![receiver.name().trim_matches('\\').to_owned()],
        TypeKind::Union => receiver.arguments().iter().flat_map(object_names).collect(),
        _ => Vec::new(),
    }
}

/// Whether every alternative of `receiver` is a known class without a
/// magic `__call`, so the methods found are the methods there are.
fn callable_receiver(snapshot: &Snapshot, receiver: &Type) -> bool {
    fn known(snapshot: &Snapshot, value: &Type) -> bool {
        match value.kind() {
            TypeKind::Null => true,
            TypeKind::Union => value.arguments().iter().all(|value| known(snapshot, value)),
            TypeKind::Object => {
                let name = value.name().trim_matches('\\');
                !name.is_empty()
                    && !snapshot.classes(name).is_empty()
                    && !eq_ignore_case(name, "stdClass")
                    && MemberResolver::new(snapshot)
                        .methods(&Type::named(name, Vec::new()), "__call")
                        .is_empty()
            }
            _ => false,
        }
    }
    !receiver.is_unknown() && known(snapshot, receiver) && !object_names(receiver).is_empty()
}

/// The methods Twig may call for `name`: per declaring class the first of
/// `name`, `getName`, `isName` and `hasName` that exists.
fn twig_called_methods<'m>(members: &'m [ResolvedMember], name: &str) -> Vec<&'m ResolvedMember> {
    let name = lowercase(name);
    let priority = |member: &ResolvedMember| {
        let method = lowercase(&member.symbol.name);
        ["", "get", "is", "has"]
            .iter()
            .position(|prefix| method.strip_prefix(prefix) == Some(name.as_str()))
            .unwrap_or(usize::MAX)
    };
    let methods: Vec<&ResolvedMember> = members
        .iter()
        .filter(|member| member.symbol.kind == SymbolKind::Method)
        .collect();
    methods
        .iter()
        .filter(|member| {
            let own = priority(member);
            !methods.iter().any(|other| {
                other.symbol.container == member.symbol.container && priority(other) < own
            })
        })
        .copied()
        .collect()
}

/// PHP tolerates extra arguments and some strings and arrays can be callable.
/// For a rewrite, require a parameter for each argument and avoid forwarding
/// a literal scalar or array as a possible closure.
fn can_forward_arguments(parameters: &[Parameter], passed: &[Passed]) -> bool {
    let variadic = parameters.last().filter(|p| p.flags.has(Flags::VARIADIC));
    passed.iter().enumerate().all(|(index, argument)| {
        let Some(parameter) = parameters.get(index).or(variadic) else {
            return false;
        };
        if parameter.ty.kind() != TypeKind::Callable {
            return true;
        }
        match argument {
            Passed::Scalar => false,
            Passed::Typed(ty) => ty.kind() != TypeKind::Array,
            Passed::Unknown => true,
        }
    })
}

/// The first scalar argument passed to a parameter that accepts no scalar.
fn scalar_mismatch(
    relations: Relations<'_>,
    snapshot: &Snapshot,
    symbol: &Symbol,
    passed: &[Passed],
) -> Option<String> {
    let parameters = &symbol.parameters;
    let bounds = template_bounds(snapshot, symbol);
    for (index, argument) in passed.iter().enumerate() {
        if !matches!(argument, Passed::Scalar) {
            continue;
        }
        let position = match parameters.get(index) {
            Some(_) => index,
            // Further arguments go to a variadic parameter, or nowhere.
            None => match parameters.last() {
                Some(last) if last.flags.has(Flags::VARIADIC) => parameters.len() - 1,
                _ => continue,
            },
        };
        let parameter = &parameters[position];
        let expected = widen_unbound_templates(&substitute(&parameter.ty, &bounds));
        if expected.is_unknown()
            || [Type::STRING, Type::INT, Type::FLOAT, Type::BOOL]
                .iter()
                .any(|scalar| relations.is_assignable_to(scalar, &expected))
        {
            continue;
        }
        return Some(format!(
            "parameter #{} (${}) expects {}, a scalar value given",
            position + 1,
            parameter.name.trim_start_matches('$'),
            expected.text()
        ));
    }
    None
}

/// Template bounds visible on `symbol` (its enclosing class first, then the
/// method itself). An unbounded template parameter accepts any type.
fn template_bounds(snapshot: &Snapshot, symbol: &Symbol) -> HashMap<String, Type> {
    let mut bounds = HashMap::new();
    let mut insert = |templates: &[swlsp_php_semantic::TemplateParameter]| {
        for template in templates {
            let bound = if template.bound.is_unknown() {
                Type::MIXED
            } else {
                substitute(&template.bound, &bounds)
            };
            bounds.insert(template.name.to_string(), bound);
        }
    };
    if let Some(container) = declaring_class_symbol(snapshot, symbol) {
        insert(container.templates());
    }
    insert(symbol.templates());
    bounds
}

/// Any remaining template variable without a bound in scope can stand for
/// any type, including a scalar.
fn widen_unbound_templates(value: &Type) -> Type {
    match value.kind() {
        TypeKind::Template => Type::MIXED,
        TypeKind::Union => Type::union(value.arguments().iter().map(widen_unbound_templates)),
        TypeKind::Intersection => {
            Type::intersection(value.arguments().iter().map(widen_unbound_templates))
        }
        _ => value.clone(),
    }
}

fn declaring_class_symbol(snapshot: &Snapshot, member: &Symbol) -> Option<Symbol> {
    let mut container = member.container.clone();
    while !container.is_empty() {
        let symbol = snapshot.symbol(container.as_str())?;
        if symbol.is_class_like() {
            return Some(symbol);
        }
        container = symbol.container;
    }
    None
}

/// Resolves `self`, `static` and `parent` across `symbol`'s signature so
/// argument checking compares concrete class types instead of raw keywords.
fn resolve_member_special_types(
    snapshot: &Snapshot,
    mut symbol: Symbol,
    receiver: &Type,
) -> Symbol {
    let (self_type, static_type, parent_type) = member_special_types(snapshot, &symbol, receiver);
    symbol.return_type =
        resolve_special_type(&symbol.return_type, &self_type, &static_type, &parent_type);
    for parameter in &mut symbol.parameters {
        parameter.ty = resolve_special_type(&parameter.ty, &self_type, &static_type, &parent_type);
        parameter.native_type = resolve_special_type(
            &parameter.native_type,
            &self_type,
            &static_type,
            &parent_type,
        );
        parameter.doc_type =
            resolve_special_type(&parameter.doc_type, &self_type, &static_type, &parent_type);
    }
    symbol
}

fn member_special_types(
    snapshot: &Snapshot,
    member: &Symbol,
    receiver: &Type,
) -> (Type, Type, Type) {
    let Some(container) = declaring_class_symbol(snapshot, member) else {
        let concrete = non_null_receiver(receiver);
        return (concrete.clone(), concrete, Type::UNKNOWN);
    };
    let declaring_name = container.fully_qualified.trim_start_matches('\\');
    let static_type = matching_receiver_object(snapshot, receiver, declaring_name)
        .unwrap_or_else(|| non_null_receiver(receiver));
    let self_type = if container.kind == SymbolKind::Trait {
        static_type.clone()
    } else if static_type.kind() == TypeKind::Object {
        let static_name = static_type.name().trim_start_matches('\\');
        if eq_ignore_case(static_name, declaring_name) {
            static_type.clone()
        } else {
            snapshot
                .as_supertype(&static_type, declaring_name)
                .unwrap_or_else(|| Type::named(declaring_name, Vec::new()))
        }
    } else {
        Type::named(declaring_name, Vec::new())
    };
    let parent_type = container
        .extends()
        .first()
        .map(|parent| {
            snapshot
                .as_supertype(&self_type, parent)
                .unwrap_or_else(|| Type::named(parent, Vec::new()))
        })
        .unwrap_or(Type::UNKNOWN);
    (self_type, static_type, parent_type)
}

fn matching_receiver_object(
    snapshot: &Snapshot,
    receiver: &Type,
    declaring_name: &str,
) -> Option<Type> {
    match receiver.kind() {
        TypeKind::Object => {
            let name = receiver.name().trim_matches('\\');
            (!name.is_empty() && snapshot.is_subtype_of(name, declaring_name))
                .then(|| receiver.clone())
        }
        TypeKind::Union => {
            let matched: Vec<Type> = receiver
                .arguments()
                .iter()
                .filter_map(|alt| matching_receiver_object(snapshot, alt, declaring_name))
                .collect();
            match matched.as_slice() {
                [] => None,
                [one] => Some(one.clone()),
                _ => Some(Type::union(matched)),
            }
        }
        _ => None,
    }
}

fn non_null_receiver(receiver: &Type) -> Type {
    match receiver.kind() {
        TypeKind::Union => {
            let non_null: Vec<Type> = receiver
                .arguments()
                .iter()
                .filter(|alt| alt.kind() != TypeKind::Null)
                .cloned()
                .collect();
            match non_null.as_slice() {
                [] => receiver.clone(),
                [one] => one.clone(),
                _ => Type::union(non_null),
            }
        }
        _ => receiver.clone(),
    }
}

fn resolve_special_type(
    value: &Type,
    self_type: &Type,
    static_type: &Type,
    parent_type: &Type,
) -> Type {
    let apply_args = |target: &Type, original: &Type| {
        if original.argument_count() == 0 || target.kind() != TypeKind::Object {
            return target.clone();
        }
        let args = original
            .arguments()
            .iter()
            .map(|arg| resolve_special_type(arg, self_type, static_type, parent_type))
            .collect();
        Type::named(target.name(), args)
    };
    let map_args = || -> Vec<Type> {
        value
            .arguments()
            .iter()
            .map(|arg| resolve_special_type(arg, self_type, static_type, parent_type))
            .collect()
    };
    match value.kind() {
        TypeKind::SelfType => apply_args(self_type, value),
        TypeKind::Static => apply_args(static_type, value),
        TypeKind::Parent => apply_args(parent_type, value),
        TypeKind::Union => Type::union(map_args()),
        TypeKind::Intersection => Type::intersection(map_args()),
        TypeKind::Object if !value.name().is_empty() && value.argument_count() > 0 => {
            Type::named(value.name(), map_args())
        }
        TypeKind::Array | TypeKind::NonEmptyArray | TypeKind::Iterable
            if value.argument_count() == 2 =>
        {
            let mut args = map_args();
            let element = args.pop().unwrap_or_default();
            let key = args.pop().unwrap_or_default();
            match value.kind() {
                TypeKind::Array => Type::array(key, element),
                TypeKind::NonEmptyArray => Type::non_empty_array(key, element),
                _ => Type::iterable(key, element),
            }
        }
        TypeKind::List | TypeKind::NonEmptyList | TypeKind::ClassString
            if value.argument_count() == 1 =>
        {
            let element = map_args().pop().unwrap_or_default();
            match value.kind() {
                TypeKind::List => Type::list(element),
                TypeKind::NonEmptyList => Type::non_empty_list(element),
                _ => Type::class_string(element),
            }
        }
        _ => value.clone(),
    }
}
