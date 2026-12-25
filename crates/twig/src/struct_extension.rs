//! Named extensions on Shopware structs. A script, template or PHP class
//! writes them with `addExtension()`, `addExtensions()` or
//! `addArrayExtension()`; a template
//! reads it back by name from the same object.
//!
//! The index stores names and locations. Twig values are typed on request
//! against the script that wrote them, so they follow the current PHP graph
//! and unsaved edits.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use swlsp_parser_twig::{query, syntax::*};
use swlsp_php_types::{Kind, ShapeField, Type};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

use crate::context::{MAX_SITES, hop, hop_depth};
use crate::inference::{SetIndex, enter, hash_key};
use crate::literal_completion::{argument_range, completion_token};
use crate::literal_value::{assigned_value, literal_string, value_node};
use crate::macros::{direct_child, literal_name};
use crate::narrowing::unwrap;
use crate::php_access::union_known_types;
use crate::template_variable::static_hash_key;
use crate::{PhpAccessResolver, accessor_member_name_node};

/// What `addArrayExtension()` wraps its hash in.
const ARRAY_STRUCT: &str = r"Shopware\Core\Framework\Struct\ArrayStruct";

/// One indexed write of an extension.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct StructExtension {
    pub name: String,
    pub file_path: String,
    /// The name inside its quotes, or the PHP expression that supplies it.
    pub range: TextRange,
    /// Extracted for PHP only. Twig is typed from its live tree.
    pub php: Option<PhpExtension>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct PhpExtension {
    pub receiver: PhpValue,
    pub value: PhpValue,
    /// Literal keys of an array extension.
    pub keys: Vec<(String, TextRange)>,
}

/// Calls keep their method, since its return type can be indexed later or
/// change independently of the file that calls it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) enum PhpValue {
    Known(Type),
    Method { receiver: Type, name: String },
}

/// The struct an array extension becomes, together with its known keys.
pub(crate) fn array_struct(class: &str, data: Type) -> Type {
    let class = Type::named(class, Vec::new());
    if data.kind() == Kind::ArrayShape {
        Type::intersection([class, data])
    } else {
        class
    }
}

pub(crate) fn array_extension(data: Type) -> Type {
    array_struct(ARRAY_STRUCT, data)
}

/// The shapes a struct also exposes through ArrayAccess.
pub(crate) fn struct_shapes(ty: &Type) -> Vec<&Type> {
    match ty.kind() {
        Kind::Intersection => ty
            .arguments()
            .iter()
            .filter(|member| member.kind() == Kind::ArrayShape)
            .collect(),
        Kind::Union => ty.arguments().iter().flat_map(struct_shapes).collect(),
        _ => Vec::new(),
    }
}

/// Twig reads an ArrayAccess offset before it looks for a PHP member.
pub(crate) fn struct_data_type(ty: &Type, name: &str) -> Option<Type> {
    let values: Vec<_> = struct_shapes(ty)
        .into_iter()
        .flat_map(Type::fields)
        .filter(|field: &&ShapeField| &*field.name == name)
        .map(|field| field.ty.clone())
        .collect();
    (!values.is_empty()).then(|| union_known_types(values))
}

struct Write {
    name: String,
    range: TextRange,
    receiver: SyntaxNode,
    value: SyntaxNode,
    array: bool,
}

fn method(call: &SyntaxNode) -> Option<(SyntaxNode, String)> {
    let accessor = unwrap(&direct_child(call, TWIG_OPERAND)?);
    let name = literal_name(&accessor_member_name_node(&accessor)?).0;
    Some((unwrap(&direct_child(&accessor, TWIG_OPERAND)?), name))
}

fn writes(root: &SyntaxNode) -> Vec<Write> {
    let sets = OnceCell::new();
    let mut result = Vec::new();
    for call in query::iterate_nodes(root, &[TWIG_FUNCTION_CALL]) {
        let Some((receiver, method)) = method(&call) else {
            continue;
        };
        if !matches!(
            method.as_str(),
            "addExtension" | "addExtensions" | "addArrayExtension"
        ) || call.ancestors().any(|scope| scope.kind() == TWIG_VERBATIM)
        {
            continue;
        }
        if method == "addExtensions" {
            let sets = sets.get_or_init(|| crate::inference::set_index(root));
            result.extend(hash_writes(sets, &call, &receiver));
        } else if let Some((name, range)) = name_argument(&call)
            && !name.is_empty()
            && let Some(value) = query::call_argument(&call, 1, "extension")
        {
            result.push(Write {
                name,
                range,
                receiver,
                value,
                array: method == "addArrayExtension",
            });
        }
    }
    result
}

/// `addExtensions({name: value})`. The hash can come from a local variable,
/// and entries with computed keys do not hide the others.
fn hash_writes(sets: &SetIndex, call: &SyntaxNode, receiver: &SyntaxNode) -> Vec<Write> {
    let Some(items) = query::call_argument(call, 0, "extensions")
        .and_then(|argument| assigned_value(sets, argument))
        .filter(|(_, hash)| hash.kind() == TWIG_LITERAL_HASH)
        .and_then(|(_, hash)| direct_child(&hash, TWIG_LITERAL_HASH_ITEMS))
    else {
        return Vec::new();
    };
    items
        .children()
        .filter_map(|pair| {
            let key = direct_child(&pair, TWIG_LITERAL_HASH_KEY)?;
            let (name, range) = static_hash_key(&key)?;
            let value = match direct_child(&pair, TWIG_EXPRESSION) {
                Some(value) => value,
                // `{name}` is short for `{name: name}`.
                None if pair.child_token_of_kind(TK_COLON).is_none() => key,
                None => return None,
            };
            (!name.is_empty()).then(|| Write {
                name,
                range,
                receiver: receiver.clone(),
                value,
                array: false,
            })
        })
        .collect()
}

pub(crate) fn struct_extensions_in_document(path: &str, root: &SyntaxNode) -> Vec<StructExtension> {
    let mut seen = HashSet::new();
    writes(root)
        .into_iter()
        // Several calls can share the entries of one local hash.
        .filter(|write| seen.insert(write.range))
        .map(|write| StructExtension {
            name: write.name,
            file_path: path.to_owned(),
            range: write.range,
            php: None,
        })
        .collect()
}

/// A literal name read from an object.
struct Read {
    owner: SyntaxNode,
    name: String,
    range: TextRange,
}

/// `page` in `page.extensions` and `page.getExtensions()`.
fn extensions_owner(node: &SyntaxNode) -> Option<SyntaxNode> {
    let node = unwrap(node);
    if node.kind() == TWIG_FUNCTION_CALL {
        let (owner, name) = method(&node)?;
        return (name == "getExtensions").then_some(owner);
    }
    let member = accessor_member_name_node(&node)?;
    (literal_name(&member).0 == "extensions")
        .then(|| direct_child(&node, TWIG_OPERAND).map(|owner| unwrap(&owner)))
        .flatten()
}

fn index_literal(lookup: &SyntaxNode) -> Option<SyntaxNode> {
    let index = direct_child(lookup, TWIG_INDEX)?;
    value_node(&direct_child(&index, TWIG_EXPRESSION)?)
        .filter(|node| node.kind() == TWIG_LITERAL_STRING)
}

fn read(node: &SyntaxNode) -> Option<Read> {
    let (owner, (name, range)) = match node.kind() {
        TWIG_FUNCTION_CALL => {
            let (owner, method) = method(node)?;
            if !matches!(method.as_str(), "getExtension" | "getExtensionOfType") {
                return None;
            }
            (owner, name_argument(node)?)
        }
        TWIG_ACCESSOR => {
            let member = accessor_member_name_node(node)?;
            let owner = extensions_owner(&direct_child(node, TWIG_OPERAND)?)?;
            (owner, literal_name(&member))
        }
        TWIG_INDEX_LOOKUP => {
            let owner = extensions_owner(&direct_child(node, TWIG_OPERAND)?)?;
            (owner, literal_string(&index_literal(node)?)?)
        }
        _ => return None,
    };
    (!name.is_empty()).then_some(Read { owner, name, range })
}

fn name_argument(call: &SyntaxNode) -> Option<(String, TextRange)> {
    literal_string(&value_node(&query::call_argument(call, 0, "name")?)?)
}

/// The object of any call that takes the name of an existing extension.
fn named_owner(call: &SyntaxNode) -> Option<SyntaxNode> {
    let (owner, method) = method(call)?;
    matches!(
        method.as_str(),
        "getExtension"
            | "getExtensionOfType"
            | "hasExtension"
            | "hasExtensionOfType"
            | "removeExtension"
    )
    .then_some(owner)
}

fn read_at(root: &SyntaxNode, offset: u32) -> Option<Read> {
    let cursor = TextSize::from(offset);
    let node = completion_token(root, cursor)?.parent()?;
    node.ancestors()
        .filter(|node| {
            matches!(
                node.kind(),
                TWIG_FUNCTION_CALL | TWIG_ACCESSOR | TWIG_INDEX_LOOKUP
            )
        })
        .find_map(|node| {
            let read = read(&node).or_else(|| {
                let (name, range) = name_argument(&node)?;
                Some(Read {
                    owner: named_owner(&node)?,
                    name,
                    range,
                })
            })?;
            read.range.contains_inclusive(cursor).then_some(read)
        })
}

/// A source location. Twig keeps the text its range was taken from, as the
/// file on disk can be older than the open document.
#[derive(Clone, Debug)]
pub struct StructExtensionTarget {
    pub path: String,
    pub range: TextRange,
    pub live_source: Option<Arc<str>>,
}

/// One PHP array can be passed to several calls.
fn unique_targets(mut targets: Vec<StructExtensionTarget>) -> Vec<StructExtensionTarget> {
    let mut seen = HashSet::new();
    targets.retain(|target| seen.insert((target.path.clone(), target.range)));
    targets
}

/// The extension named at the cursor and the places that add it.
pub struct StructExtensionRead {
    pub name: String,
    pub range: TextRange,
    pub ty: Type,
    pub targets: Vec<StructExtensionTarget>,
}

/// Names to offer at an unfinished read.
pub struct StructExtensionNames {
    pub range: TextRange,
    pub quoted: bool,
    /// The name and the first file that adds it.
    pub names: BTreeMap<String, String>,
}

/// An indexed writer that fits the object it is read from.
struct Writer {
    extension: StructExtension,
    site: Option<(SyntaxNode, Write)>,
}

impl Writer {
    fn target(&self) -> StructExtensionTarget {
        StructExtensionTarget {
            path: self.extension.file_path.clone(),
            range: self.extension.range,
            live_source: self
                .site
                .as_ref()
                .map(|(root, _)| root.text_string().into()),
        }
    }
}

/// Where the keys of a value are written.
enum KeySource {
    Hash {
        path: String,
        root: SyntaxNode,
        hash: SyntaxNode,
    },
    Php(StructExtension),
}

impl PhpAccessResolver<'_> {
    fn php_value_type(&self, value: &PhpValue) -> Type {
        match value {
            PhpValue::Known(ty) => ty.clone(),
            PhpValue::Method { receiver, name } => self.cached_php_member_type(receiver, name),
        }
    }

    /// Objects known not to be structs have unrelated methods of this name,
    /// such as `SplFileInfo::getExtension()`.
    fn extendable(&self, receiver: &Type) -> bool {
        match receiver.kind() {
            Kind::Unknown | Kind::Mixed => true,
            Kind::Union | Kind::Intersection => receiver
                .arguments()
                .iter()
                .any(|member| self.extendable(member)),
            Kind::Object => {
                self.snapshot().classes(receiver.name()).is_empty()
                    || !self
                        .php_members(receiver, "addExtension")
                        .members
                        .is_empty()
            }
            _ => false,
        }
    }

    /// Whether both expressions can denote the same object. An unresolved
    /// type is not evidence against it.
    fn may_be_same_object(&self, left: &Type, right: &Type) -> bool {
        let classes = |ty: &Type| -> Vec<Type> {
            let members = match ty.kind() {
                Kind::Union | Kind::Intersection => ty.arguments(),
                _ => std::slice::from_ref(ty),
            };
            members
                .iter()
                .filter(|member| member.kind() == Kind::Object && !member.name().is_empty())
                .cloned()
                .collect()
        };
        let (left, right) = (classes(left), classes(right));
        left.is_empty()
            || right.is_empty()
            || left.iter().any(|a| {
                right.iter().any(|b| {
                    self.snapshot().is_subtype_of(a.name(), b.name())
                        || self.snapshot().is_subtype_of(b.name(), a.name())
                })
            })
    }

    fn writer_for(&self, extension: StructExtension, owner: &Type) -> Option<Writer> {
        if let Some(php) = &extension.php {
            return self
                .may_be_same_object(&self.php_value_type(&php.receiver), owner)
                .then_some(Writer {
                    extension,
                    site: None,
                });
        }
        let _hop = hop()?;
        let path = &extension.file_path;
        let root = self.caller_root(self.twig?, path)?;
        let resolver = self.in_template(path, &root);
        let write = writes(&root)
            .into_iter()
            .filter(|write| write.range == extension.range && write.name == extension.name)
            .find(|write| {
                let receiver = resolver.expression_type(path, &root, Some(&write.receiver));
                self.may_be_same_object(&receiver, owner)
            })?;
        Some(Writer {
            extension,
            site: Some((root, write)),
        })
    }

    fn writers(&self, path: &str, root: &SyntaxNode, read: &Read) -> Vec<Writer> {
        let Some(twig) = self.twig else {
            return Vec::new();
        };
        // Most names have no known writer. Look them up before typing.
        let extensions = twig.struct_extensions(&read.name, self.live);
        if extensions.is_empty() {
            return Vec::new();
        }
        let owner = self.expression_type(path, root, Some(&read.owner));
        if !self.extendable(&owner) {
            return Vec::new();
        }
        extensions
            .into_iter()
            .filter_map(|extension| self.writer_for(extension, &owner))
            .collect()
    }

    fn written_type(&self, writer: &Writer) -> Type {
        if let Some(php) = &writer.extension.php {
            return self.php_value_type(&php.value);
        }
        let (Some((root, write)), Some(_hop)) = (&writer.site, hop()) else {
            return Type::unknown();
        };
        let path = &writer.extension.file_path;
        let resolver = self.in_template(path, root);
        let value = if write.value.kind() == TWIG_LITERAL_HASH_KEY {
            resolver.name_type_at(path, root, &write.value, &write.name)
        } else {
            resolver.expression_type(path, root, Some(&write.value))
        };
        if write.array {
            array_extension(value)
        } else {
            value
        }
    }

    fn written_types(&self, writers: &[Writer]) -> Type {
        // Like callers, a widely used name has no single useful type.
        if writers.len() > MAX_SITES {
            return Type::unknown();
        }
        union_known_types(writers.iter().map(|w| self.written_type(w)).collect())
    }

    /// The value behind `getExtension('name')` or `extensions.name`. The
    /// known writers are evidence for suggestions only, since any other code
    /// could replace the extension.
    pub(crate) fn struct_extension_type(
        &self,
        path: &str,
        root: &SyntaxNode,
        node: &SyntaxNode,
    ) -> Option<Type> {
        if !self.lenient {
            return None;
        }
        let read = read(node)?;
        let cacheable = self.is_prepared(root) && self.invocation.is_none();
        let key = (path.to_owned(), read.range.start(), hop_depth());
        if cacheable && let Some(known) = self.cross.extensions.borrow().get(&key) {
            return known.clone();
        }
        let ty = self.written_types(&self.writers(path, root, &read));
        let result = (!ty.is_unknown()).then_some(ty);
        if cacheable {
            self.cross
                .extensions
                .borrow_mut()
                .insert(key, result.clone());
        }
        result
    }

    /// The extension name at the cursor, if a known writer adds it.
    pub fn struct_extension_at(
        &self,
        path: &str,
        root: &SyntaxNode,
        offset: u32,
    ) -> Option<StructExtensionRead> {
        let read = read_at(root, offset)?;
        let writers = self.writers(path, root, &read);
        if writers.is_empty() {
            return None;
        }
        Some(StructExtensionRead {
            ty: self.written_types(&writers),
            targets: unique_targets(writers.iter().map(Writer::target).collect()),
            name: read.name,
            range: read.range,
        })
    }

    /// The keys behind a member of an extension, through local variables
    /// and nested hashes.
    pub fn struct_extension_keys(
        &self,
        path: &str,
        root: &SyntaxNode,
        name: &SyntaxNode,
    ) -> Vec<StructExtensionTarget> {
        let Some(accessor) = name.ancestors().skip(1).find(|node| {
            node.kind() == TWIG_ACCESSOR && accessor_member_name_node(node).as_ref() == Some(name)
        }) else {
            return Vec::new();
        };
        let Some(receiver) = direct_child(&accessor, TWIG_OPERAND) else {
            return Vec::new();
        };
        let key = literal_name(name).0;
        let mut result = Vec::new();
        for source in self.key_sources(path, root, &receiver) {
            match source {
                KeySource::Hash { path, root, hash } => {
                    if let Some((range, _)) = hash_entry(&hash, &key) {
                        result.push(StructExtensionTarget {
                            path,
                            range,
                            live_source: Some(root.text_string().into()),
                        });
                    }
                }
                KeySource::Php(extension) => {
                    for (_, range) in extension
                        .php
                        .iter()
                        .flat_map(|php| &php.keys)
                        .filter(|(name, _)| *name == key)
                    {
                        result.push(StructExtensionTarget {
                            path: extension.file_path.clone(),
                            range: *range,
                            live_source: None,
                        });
                    }
                }
            }
        }
        unique_targets(result)
    }

    fn key_sources(&self, path: &str, root: &SyntaxNode, node: &SyntaxNode) -> Vec<KeySource> {
        let Some(_level) = enter() else {
            return Vec::new();
        };
        let node = unwrap(node);
        if let Some(read) = read(&node) {
            let writers = self.writers(path, root, &read);
            let Some(_hop) = hop() else {
                return Vec::new();
            };
            return writers
                .into_iter()
                .flat_map(|writer| match writer.site {
                    Some((root, write)) => {
                        let path = &writer.extension.file_path;
                        self.in_template(path, &root)
                            .key_sources(path, &root, &write.value)
                    }
                    None => vec![KeySource::Php(writer.extension)],
                })
                .collect();
        }
        match node.kind() {
            TWIG_LITERAL_HASH => vec![KeySource::Hash {
                path: path.to_owned(),
                root: root.clone(),
                hash: node,
            }],
            TWIG_LITERAL_NAME => self
                .unique_assignment(root, &node)
                .map(|value| self.key_sources(path, root, &value))
                .unwrap_or_default(),
            TWIG_ACCESSOR | TWIG_INDEX_LOOKUP => {
                let key = if node.kind() == TWIG_ACCESSOR {
                    accessor_member_name_node(&node).map(|name| literal_name(&name).0)
                } else {
                    index_literal(&node)
                        .and_then(|literal| literal_string(&literal))
                        .map(|(key, _)| key)
                };
                let (Some(key), Some(receiver)) = (key, direct_child(&node, TWIG_OPERAND)) else {
                    return Vec::new();
                };
                self.key_sources(path, root, &receiver)
                    .into_iter()
                    .flat_map(|source| match source {
                        KeySource::Hash { path, root, hash } => hash_entry(&hash, &key)
                            .and_then(|(_, value)| value)
                            .map(|value| {
                                self.in_template(&path, &root)
                                    .key_sources(&path, &root, &value)
                            })
                            .unwrap_or_default(),
                        KeySource::Php(_) => Vec::new(),
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// Extensions for the name argument or `extensions['…']` at the cursor.
    pub fn struct_extension_names_at(
        &self,
        path: &str,
        root: &SyntaxNode,
        offset: u32,
        cancelled: impl Fn() -> bool,
    ) -> Option<StructExtensionNames> {
        let cursor = TextSize::from(offset);
        let node = completion_token(root, cursor)?.parent()?;
        let (owner, range, quoted) = if let Some(literal) = query::literal_string_at(&node)
            && let Some(lookup) = literal
                .ancestors()
                .find(|node| node.kind() == TWIG_INDEX_LOOKUP)
            && index_literal(&lookup).as_ref() == Some(&literal)
        {
            let owner = extensions_owner(&direct_child(&lookup, TWIG_OPERAND)?)?;
            let range = literal_string(&literal)?.1;
            if !range.contains_inclusive(cursor) {
                return None;
            }
            (owner, range, true)
        } else {
            let call = query::function_call_at(&node)?;
            let owner = named_owner(&call)?;
            let (range, quoted) = argument_range(&call, "name", cursor)?;
            (owner, range, quoted)
        };
        Some(StructExtensionNames {
            range,
            quoted,
            names: self.names_on(path, root, &owner, cancelled),
        })
    }

    /// Extensions for a member of `page.extensions`.
    pub fn struct_extension_members(
        &self,
        path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
        cancelled: impl Fn() -> bool,
    ) -> Option<BTreeMap<String, String>> {
        let owner = extensions_owner(&direct_child(accessor, TWIG_OPERAND)?)?;
        Some(self.names_on(path, root, &owner, cancelled))
    }

    fn names_on(
        &self,
        path: &str,
        root: &SyntaxNode,
        owner: &SyntaxNode,
        cancelled: impl Fn() -> bool,
    ) -> BTreeMap<String, String> {
        let mut names = BTreeMap::new();
        let Some(twig) = self.twig else {
            return names;
        };
        let owner = self.expression_type(path, root, Some(owner));
        if !self.extendable(&owner) {
            return names;
        }
        for extension in twig.all_struct_extensions() {
            if cancelled() {
                return BTreeMap::new();
            }
            if names.contains_key(&extension.name) {
                continue;
            }
            if let Some(writer) = self.writer_for(extension, &owner) {
                names.insert(writer.extension.name, writer.extension.file_path);
            }
        }
        names
    }

    /// Known keys of structs built from a hash.
    pub(crate) fn struct_keys(receiver: &Type, keys: &mut BTreeSet<String>) {
        for shape in struct_shapes(receiver) {
            keys.extend(shape.fields().iter().map(|field| field.name.to_string()));
        }
    }
}

/// The key and value of the last entry named `key`, which wins in Twig.
fn hash_entry(hash: &SyntaxNode, key: &str) -> Option<(TextRange, Option<SyntaxNode>)> {
    let items = direct_child(hash, TWIG_LITERAL_HASH_ITEMS)?;
    items
        .children()
        .filter_map(|pair| {
            let node = direct_child(&pair, TWIG_LITERAL_HASH_KEY)?;
            (hash_key(&node).as_deref() == Some(key)).then(|| {
                (
                    node.range_trimmed_trivia(),
                    direct_child(&pair, TWIG_EXPRESSION),
                )
            })
        })
        .last()
}
