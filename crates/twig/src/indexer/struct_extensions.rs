//! The catalog of struct extension writers, and their extraction from PHP.
use swlsp_parser_php::{query, syntax::*};
use swlsp_php::DocumentTypeExt as _;
use swlsp_php_semantic::Document;
use swlsp_php_types::{Kind, ShapeField, Type};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt as _, TextRange};
use swlsp_textutil::eq_ignore_case;

use super::cms::local_initializer;
use super::{Records, TwigIndexer};
use crate::extension_parser::last_name_part;
use crate::reference::{php_string_is_static, string_content_range};
use crate::struct_extension::{
    PhpExtension, PhpValue, StructExtension, array_extension, array_struct,
};

pub(super) fn may_add_extension(source: &str) -> bool {
    source.contains("addExtension") || source.contains("addArrayExtension")
}

pub(super) fn records(extensions: Vec<StructExtension>) -> Records<Vec<StructExtension>> {
    let mut records = Records::<Vec<_>>::new();
    for extension in extensions {
        records
            .entry(extension.name.clone())
            .or_default()
            .push(extension);
    }
    records
}

fn value(node: &SyntaxNode, document: &Document) -> PhpValue {
    if node.kind() == PHP_MEMBER_CALL
        && let Some(receiver) = query::call_receiver(node)
    {
        let receiver = document.type_of(&receiver).ty;
        if receiver.kind() == Kind::Object && !receiver.name().is_empty() {
            return PhpValue::Method {
                receiver,
                name: query::call_method_name(node),
            };
        }
    }
    PhpValue::Known(document.type_of(node).ty)
}

fn static_string(node: &SyntaxNode) -> Option<(String, TextRange)> {
    (node.kind() == PHP_STRING && php_string_is_static(node)).then(|| {
        (
            query::string_value(node),
            string_content_range(&node.text_string(), node.text_range()),
        )
    })
}

/// A literal, or a constant whose value this file declares.
fn extension_name(node: &SyntaxNode, document: &Document) -> Option<(String, TextRange)> {
    static_string(node)
        .or_else(|| {
            let ty = document.type_of(node).ty;
            (ty.kind() == Kind::LiteralString)
                .then(|| (ty.name().to_owned(), node.range_trimmed_trivia()))
        })
        .filter(|(name, _)| !name.is_empty())
}

/// The shape of an array whose keys are all literal, and where they are.
fn array_data(array: &SyntaxNode, document: &Document) -> Option<(Type, Vec<(String, TextRange)>)> {
    if array.kind() != PHP_ARRAY {
        return None;
    }
    let mut fields = Vec::new();
    let mut keys = Vec::new();
    for item in query::array_items(array) {
        let (key, range) = static_string(&query::array_item_key(&item)?)?;
        let ty = document.type_of(&query::array_item_value(&item)?).ty;
        let ty = if ty.is_unknown() { Type::mixed() } else { ty };
        fields.push(ShapeField::new(&key, ty));
        keys.push((key, range));
    }
    (!fields.is_empty()).then(|| (Type::array_shape(fields, false), keys))
}

/// Follow a variable to its only assignment in the same block.
fn source(call: &SyntaxNode, argument: SyntaxNode) -> SyntaxNode {
    if argument.kind() != PHP_VARIABLE {
        return argument;
    }
    query::function_like_at(call)
        .and_then(|function| local_initializer(&function, &argument))
        .unwrap_or(argument)
}

fn argument(call: &SyntaxNode, index: usize, name: &str) -> Option<SyntaxNode> {
    let position = query::arguments(call)
        .position(|argument| eq_ignore_case(&query::argument_name(&argument), name));
    if let Some(position) = position {
        return query::argument_expression(call, position);
    }
    query::argument_name(&query::argument(call, index)?)
        .is_empty()
        .then(|| query::argument_expression(call, index))?
}

/// The stored value, and its literal keys if it wraps an array.
fn struct_value(source: &SyntaxNode, document: &Document) -> (PhpValue, Vec<(String, TextRange)>) {
    if source.kind() == PHP_OBJECT_CREATION
        && let ty = document.type_of(source).ty
        && matches!(last_name_part(ty.name()), "ArrayStruct" | "ArrayEntity")
        && let Some(data) = query::argument_expression(source, 0)
        && let Some((data, keys)) = array_data(&data, document)
    {
        return (PhpValue::Known(array_struct(ty.name(), data)), keys);
    }
    (value(source, document), Vec::new())
}

fn extensions(call: &SyntaxNode, path: &str, document: &Document) -> Option<Vec<StructExtension>> {
    let method = query::call_method_name(call);
    let extension = |(name, range), (value, keys)| StructExtension {
        name,
        file_path: path.to_owned(),
        range,
        php: Some(PhpExtension {
            receiver: value_of_receiver(call, document),
            value,
            keys,
        }),
    };
    if eq_ignore_case(&method, "addExtensions") {
        let array = source(call, argument(call, 0, "extensions")?);
        if array.kind() != PHP_ARRAY {
            return None;
        }
        return Some(
            query::array_items(&array)
                .iter()
                .filter_map(|item| {
                    let name = extension_name(&query::array_item_key(item)?, document)?;
                    let value = source(call, query::array_item_value(item)?);
                    Some(extension(name, struct_value(&value, document)))
                })
                .collect(),
        );
    }
    let array = eq_ignore_case(&method, "addArrayExtension");
    if !array && !eq_ignore_case(&method, "addExtension") {
        return None;
    }
    let name = extension_name(&argument(call, 0, "name")?, document)?;
    let source = source(call, argument(call, 1, "extension")?);
    let value = if !array {
        struct_value(&source, document)
    } else if let Some((data, keys)) = array_data(&source, document) {
        (PhpValue::Known(array_extension(data)), keys)
    } else {
        let data = document.type_of(&source).ty;
        (PhpValue::Known(array_extension(data)), Vec::new())
    };
    Some(vec![extension(name, value)])
}

fn value_of_receiver(call: &SyntaxNode, document: &Document) -> PhpValue {
    query::call_receiver(call).map_or_else(
        || PhpValue::Known(Type::unknown()),
        |receiver| value(&receiver, document),
    )
}

pub(super) fn extensions_in_php(
    path: &str,
    root: &SyntaxNode,
    document: &Document,
) -> Vec<StructExtension> {
    query::nodes(root, &[PHP_MEMBER_CALL])
        .into_iter()
        .filter_map(|call| extensions(&call, path, document))
        .flatten()
        .collect()
}

impl TwigIndexer {
    /// Writers of one extension. Scripts count only while their domain is
    /// enabled.
    pub(crate) fn struct_extensions(&self, name: &str, live: bool) -> Vec<StructExtension> {
        let indexed = self.struct_extensions.get_values(name).unwrap_or_default();
        self.current_extensions(indexed, live, Some(name))
    }

    pub(crate) fn all_struct_extensions(&self) -> Vec<StructExtension> {
        let indexed = self.struct_extensions.get_all_values().unwrap_or_default();
        self.current_extensions(indexed, true, None)
    }

    fn current_extensions(
        &self,
        indexed: Vec<Vec<StructExtension>>,
        live: bool,
        name: Option<&str>,
    ) -> Vec<StructExtension> {
        let mut result: Vec<_> = indexed.into_iter().flatten().collect();
        if live {
            self.overlay_struct_extensions(&mut result, name);
        }
        result.retain(|extension| {
            !crate::is_script_path(&extension.file_path) || self.has_app_scripts()
        });
        result.sort_by(|a, b| {
            (&a.name, &a.file_path, a.range.start()).cmp(&(&b.name, &b.file_path, b.range.start()))
        });
        result
    }
}
