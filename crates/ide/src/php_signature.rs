//! Copying the signature of a PHP method into generated code of another class.

use swlsp_lsp::BoxError;
use swlsp_parser_php::query;
use swlsp_parser_php::syntax::{PHP_PARAMETER, TK_NUMBER, TK_STRING};
use swlsp_php::NameResolver;
use swlsp_php_rewrite::Editor;
use swlsp_php_semantic::{Parameter, SymbolKind, SymbolView};
use swlsp_php_types::{Kind, Type};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

/// Resolves relative native types (`self`, `parent`) against `owner` without
/// materializing `owner`, and rejects non-native types.
pub fn resolve_native_type(ty: &Type, owner: SymbolView<'_>) -> Option<Type> {
    match ty.kind() {
        Kind::Object if !ty.name().is_empty() => Some(Type::named(ty.name(), Vec::new())),
        Kind::SelfType if owner.kind() != SymbolKind::Trait => {
            Some(Type::named(owner.fully_qualified(), Vec::new()))
        }
        Kind::Parent if owner.kind() != SymbolKind::Trait => {
            let parent = owner.hierarchy_names().1.first()?;
            Some(Type::named(parent.as_str(), Vec::new()))
        }
        Kind::Union => {
            let args = ty
                .arguments()
                .iter()
                .map(|arg| resolve_native_type(arg, owner))
                .collect::<Option<Vec<_>>>()?;
            Some(Type::union(args))
        }
        Kind::Intersection => {
            let args = ty
                .arguments()
                .iter()
                .map(|arg| resolve_native_type(arg, owner))
                .collect::<Option<Vec<_>>>()?;
            Some(Type::intersection(args))
        }
        Kind::Never
        | Kind::Mixed
        | Kind::Void
        | Kind::Null
        | Kind::Bool
        | Kind::True
        | Kind::False
        | Kind::Int
        | Kind::Float
        | Kind::String
        | Kind::Object
        | Kind::Array
        | Kind::Iterable
        | Kind::Callable
        | Kind::Static
        | Kind::SelfType
        | Kind::Parent => Some(ty.clone()),
        _ => None,
    }
}

/// The source of a native type, importing the classes it names.
pub fn render_type(ty: &Type, editor: &mut Editor<'_>) -> Result<String, BoxError> {
    match ty.kind() {
        Kind::Object if !ty.name().is_empty() => Ok(editor.class_reference(ty.name())?),
        Kind::Union | Kind::Intersection => {
            let args = ty.arguments();
            if ty.kind() == Kind::Union
                && args.len() == 2
                && args.iter().any(|a| a.kind() == Kind::Null)
            {
                let other = args
                    .iter()
                    .find(|a| a.kind() != Kind::Null)
                    .ok_or(swlsp_rewrite::HandleError::Stale)?;
                if !matches!(other.kind(), Kind::Intersection | Kind::False | Kind::True) {
                    return Ok(format!("?{}", render_type(other, editor)?));
                }
            }
            let mut values = Vec::with_capacity(args.len());
            for a in args {
                let text = render_type(a, editor)?;
                values.push(if a.kind() == Kind::Intersection {
                    format!("({text})")
                } else {
                    text
                });
            }
            Ok(values.join(if ty.kind() == Kind::Union { "|" } else { "&" }))
        }
        _ => Ok(ty.kind().as_str().to_owned()),
    }
}

/// The expression of a parameter's default.
fn default_node(root: &SyntaxNode, parameter: &Parameter) -> Option<SyntaxNode> {
    let declaration = root
        .token_at(parameter.selection_range.start())?
        .parent()?
        .ancestors()
        .find(|n| n.kind() == PHP_PARAMETER)?;
    if query::parameter_name(&declaration) != parameter.name.as_str() {
        return None;
    }
    let node = query::parameter_default(&declaration)?;
    (node.range_trimmed_trivia() == parameter.default_range).then_some(node)
}

/// The class and the name of a class constant used as a parameter's default.
/// `owner` is the class that declares the method.
pub fn constant_default(
    root: &SyntaxNode,
    parameter: &Parameter,
    owner: SymbolView<'_>,
) -> Option<(String, String)> {
    let text = default_node(root, parameter)?.text().to_string();
    let (class, constant) = text.trim().split_once("::")?;
    let identifier = |value: &str| {
        !value.is_empty()
            && value
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '\\'))
    };
    if !identifier(class) || !identifier(constant) {
        return None;
    }
    let class = match class.to_ascii_lowercase().as_str() {
        "self" => owner.fully_qualified().to_owned(),
        "static" | "parent" => return None,
        _ => NameResolver::new(root).resolve(class),
    };
    Some((
        class.trim_start_matches('\\').to_owned(),
        constant.to_owned(),
    ))
}

/// The source of a parameter's default. Only copies defaults that retain their meaning in a different namespace.
pub fn literal_default(root: &SyntaxNode, parameter: &Parameter) -> Option<String> {
    let node = default_node(root, parameter)?;
    for token in node
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
    {
        let text = token.text().trim();
        if !matches!(token.kind(), TK_STRING | TK_NUMBER)
            && !matches!(
                text.to_ascii_lowercase().as_str(),
                "" | "["
                    | "]"
                    | "("
                    | ")"
                    | "array"
                    | ","
                    | "=>"
                    | "-"
                    | "+"
                    | "true"
                    | "false"
                    | "null"
            )
        {
            return None;
        }
    }
    let text = node.text().to_string();
    // Reindenting a multiline string would change its value.
    (!text.trim().contains(['\n', '\r'])).then(|| text.trim().to_owned())
}
