//! Redundant declarations in a concrete class hierarchy.

use super::*;
use swlsp_parser_php::syntax::{
    PHP_EXPRESSION_STATEMENT, PHP_NAMED_ARGUMENT, PHP_VARIABLE, TK_BLOCK_COMMENT, TK_ELLIPSIS,
    TK_LINE_COMMENT,
};
use swlsp_php_semantic::SymbolView;

const CODE: &str = "php.redundantOverride";

impl DiagnosticRun<'_> {
    pub(super) fn add_redundant_overrides(&mut self, ctx: &Context) {
        if !self.document.parse_errors().is_empty() {
            return;
        }
        let resolver = MemberResolver::new(self.snapshot);
        for method in &self.semantic.symbols {
            if method.kind != SymbolKind::Method {
                continue;
            }
            if ctx.is_cancelled() {
                return;
            }
            if !eligible(method) || self.suppressed(method.selection_range, CODE) {
                continue;
            }
            let Some(class) = self.snapshot.symbol_view(method.container.as_str()) else {
                continue;
            };
            // Only a scoped call can still match if the binder ruled out a copy.
            if method.method_body_hash == 0
                && !method.flags.has(Flags::EMPTY_BODY)
                && !self
                    .document
                    .source()
                    .get(std::ops::Range::<usize>::from(method.body_range))
                    .is_some_and(|body| body.contains("::"))
            {
                continue;
            }
            let Some(inherited) = resolver.inherited_method(class, &method.name) else {
                continue;
            };
            // Avoid lazy return inference (and a potential read of the parent's
            // source). Only the stored declaration and native signature matter.
            let parent = inherited.materialize_stored();
            if !eligible(&parent) || !same_signature(method, &parent) {
                continue;
            }
            let Some((node, reason)) = self.redundancy(method, &parent, resolver) else {
                continue;
            };
            self.diagnostics.push(
                problem(
                    CODE,
                    method.selection_range,
                    DiagnosticSeverity::WARNING,
                    format!(
                        "Redundant override. This method {reason} {}.",
                        parent.fully_qualified
                    ),
                )
                .with_removal(node, "Remove redundant override"),
            );
        }
    }

    fn redundancy(
        &self,
        method: &Symbol,
        parent: &Symbol,
        resolver: MemberResolver<'_>,
    ) -> Option<(SyntaxNode, &'static str)> {
        let name = self
            .root
            .token_at(method.selection_range.start())?
            .parent()?;
        let node = query::method_at(&name)?;
        let body = node.child_node_of_kind(PHP_BLOCK)?;
        let reason = if method.flags.has(Flags::EMPTY_BODY) && parent.flags.has(Flags::EMPTY_BODY)
            || method.method_body_hash != 0
                && method.method_body_hash == parent.method_body_hash
                && same_member_access(&body, resolver, parent)
        {
            "duplicates"
        } else if forwards(&body, parent) {
            "only forwards to"
        } else {
            return None;
        };
        // Preserve documentation and explicitly intentional no-ops.
        let commented = node
            .descendants_with_tokens()
            .any(|item| matches!(item.kind(), TK_BLOCK_COMMENT | TK_LINE_COMMENT));
        (!commented).then_some((node, reason))
    }
}

// A relative native type can have different meanings in the two classes.
fn independent_type(ty: &Type) -> bool {
    !matches!(ty.kind(), Kind::SelfType | Kind::Parent | Kind::Error)
        && ty.arguments().iter().all(independent_type)
}

fn eligible(method: &Symbol) -> bool {
    let excluded = Flags::FINAL
        | Flags::ABSTRACT
        | Flags::SOFT_ABSTRACT
        | Flags::SOFT_FINAL
        | Flags::SYNTHETIC
        | Flags::GENERATED_STUB
        | Flags::BY_REFERENCE
        | Flags::DEPRECATED;
    // Explicitly forwarding an omitted default changes func_num_args().
    method.visibility != Visibility::Private
        && !method.body_range.is_empty()
        && !method.flags.has(excluded)
        && independent_type(&method.native_type)
        && method
            .attributes()
            .iter()
            .all(|a| a.name.eq_ignore_ascii_case("Override"))
        && method.parameters.iter().all(|p| {
            !p.flags.has(Flags::PROMOTED)
                && p.attributes.is_empty()
                && !p.optional
                && independent_type(&p.native_type)
        })
}

fn same_signature(method: &Symbol, parent: &Symbol) -> bool {
    method.name == parent.name
        && method.visibility == parent.visibility
        && method.flags.has(Flags::STATIC) == parent.flags.has(Flags::STATIC)
        && method.native_type == parent.native_type
        && method.parameters.len() == parent.parameters.len()
        && method
            .parameters
            .iter()
            .zip(&parent.parameters)
            .all(|(a, b)| a.name == b.name && a.flags == b.flags && a.native_type == b.native_type)
}

// The statement must be the entire body. In particular, calling the parent
// and dropping its result is not equivalent to returning it.
fn forwards(body: &SyntaxNode, method: &Symbol) -> bool {
    let mut statements = body.children();
    let Some(statement) = statements.next() else {
        return false;
    };
    let no_value = matches!(method.native_type.kind(), Kind::Void | Kind::Never)
        || method.name.eq_ignore_ascii_case("__construct")
        || method.name.eq_ignore_ascii_case("__destruct");
    let preserves_result = match statement.kind() {
        PHP_EXPRESSION_STATEMENT => {
            no_value || method.native_type.is_unknown() && method.flags.has(Flags::EMPTY_BODY)
        }
        PHP_RETURN_STATEMENT => !no_value,
        _ => false,
    };
    if !preserves_result || statements.next().is_some() {
        return false;
    }
    let Some(call) = statement.child_node_of_kind(PHP_SCOPED_CALL) else {
        return false;
    };
    if !query::call_receiver(&call)
        .is_some_and(|receiver| query::name_value(&receiver).eq_ignore_ascii_case("parent"))
        || !query::call_method_name(&call).eq_ignore_ascii_case(&method.name)
    {
        return false;
    }
    let mut arguments = query::arguments(&call);
    method.parameters.iter().all(|parameter| {
        let Some(argument) = arguments.next() else {
            return false;
        };
        if argument.kind() == PHP_NAMED_ARGUMENT
            && query::argument_name(&argument) != parameter.name.trim_start_matches('$')
        {
            return false;
        }
        argument.child_token_of_kind(TK_ELLIPSIS).is_some() == parameter.flags.has(Flags::VARIADIC)
            && argument
                .child_node_of_kind(PHP_VARIABLE)
                .is_some_and(|variable| {
                    variable.text().to_string().trim() == parameter.name.as_str()
                })
    }) && arguments.next().is_none()
}

// Identical text can name different private members in two class scopes.
// Accept only direct, known public/protected members on the same object.
fn same_member_access(body: &SyntaxNode, resolver: MemberResolver<'_>, parent: &Symbol) -> bool {
    body.descendants()
        .filter(|node| matches!(node.kind(), PHP_MEMBER_ACCESS | PHP_MEMBER_CALL))
        .all(|node| {
            let Some(receiver) = node.children().next() else {
                return false;
            };
            let Some(name) = node.child_node_of_kind(PHP_NAME) else {
                return false;
            };
            if receiver.kind() != PHP_VARIABLE || query::variable_key(&receiver) != "$this" {
                return false;
            }
            let Some(owner) = resolver
                .snapshot
                .and_then(|s| s.symbol_view(parent.container.as_str()))
            else {
                return false;
            };
            let ty = Type::named(owner.fully_qualified(), Vec::new());
            let name = query::name_value(&name);
            let mut visible = false;
            let check = |member: SymbolView<'_>| {
                visible = member.visibility() != Visibility::Private;
                false
            };
            if node.kind() == PHP_MEMBER_CALL {
                resolver.visit_method_ids(&ty, &name, check);
            } else {
                resolver.visit_property_ids(&ty, &name, check);
            }
            visible
        })
}
