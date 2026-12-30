//! Twig attribute access resolved against the PHP semantic graph.

use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use swlsp_syntax::SyntaxNodeExt as _;

use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax::*;
use swlsp_php::PhpIndex;
use swlsp_php_resolver::{MemberResolver, NameContext, ResolvedMember};
use swlsp_php_semantic::{Flags, Snapshot, Symbol, Visibility};
use swlsp_php_types::{Kind as TypeKind, Type};
use swlsp_syntax::{Kind, SyntaxNode, TextRange, TextSize};
use swlsp_textutil::eq_ignore_case;

use crate::extension_parser::{callback_method_name, last_name_part};
use crate::indexer::TwigIndexer;
use crate::inference::{SetIndex, set_index};
use crate::path::template_names;
use crate::types_tag::types_tag_declarations;

pub const TWIG_LOOP_CONTEXT_CLASS: &str = "Twig\\Runtime\\LoopContext";

const TWIG3_LOOP_VARIABLES: [&str; 8] = [
    "index",
    "index0",
    "revindex",
    "revindex0",
    "first",
    "last",
    "length",
    "parent",
];

/// The fixed loop keys exposed by Twig 3. Twig 4 replaces this array-shaped
/// value with `Twig\Runtime\LoopContext`.
pub fn twig3_loop_variables() -> Vec<String> {
    TWIG3_LOOP_VARIABLES
        .iter()
        .map(|name| (*name).to_owned())
        .collect()
}

/// Twig 4's loop object when that runtime is installed.
pub fn loop_context_type(index: Option<&PhpIndex>) -> Option<Type> {
    index?.find_class(TWIG_LOOP_CONTEXT_CLASS)?;
    Some(Type::named(TWIG_LOOP_CONTEXT_CLASS, Vec::new()))
}

/// Whether `accessor` is a direct `loop.member` access inside the body of a
/// Twig for loop. A for-else body does not expose that loop's context.
pub fn loop_accessor_in_scope(accessor: &SyntaxNode) -> bool {
    if !direct_loop_accessor(accessor) {
        return false;
    }
    let offset = accessor.text_range().start();
    for current in accessor.ancestors().skip(1) {
        if current.kind() != TWIG_FOR {
            continue;
        }
        if let Some(body) = current.children().find(|child| child.kind() == BODY)
            && body.text_range().contains(offset)
        {
            return true;
        }
    }
    false
}

fn direct_loop_accessor(accessor: &SyntaxNode) -> bool {
    if accessor.kind() != TWIG_ACCESSOR {
        return false;
    }
    let operands = direct_twig_children(accessor, TWIG_OPERAND);
    let Some(first) = operands.first() else {
        return false;
    };
    first_twig_child(first).is_some_and(|root| {
        root.kind() == TWIG_LITERAL_NAME && eq_ignore_case(root.text_string().trim(), "loop")
    })
}

/// The result of resolving one Twig attribute access.
#[derive(Clone, Debug)]
pub struct PhpMemberResolution {
    pub name: String,
    pub name_node: SyntaxNode,
    pub receiver: Type,
    pub members: Vec<ResolvedMember>,
}

#[derive(Clone)]
struct ContextName {
    ty: Type,
    input: bool,
}

type TemplateVariableMap = (String, Rc<HashMap<String, Type>>);

/// Reuse parse-derived facts and render arguments across different names
/// read from the same caller. Annotations and `set` indexes are computed
/// lazily because many callers only supply a literal `with` hash or have no
/// top-level assignments.
#[derive(Clone)]
struct CallerFacts {
    root: SyntaxNode,
    imports: Rc<OnceCell<crate::macros::MacroImports>>,
    macro_references: Rc<OnceCell<Rc<Vec<crate::MacroReference>>>>,
    has_instanceof: Rc<OnceCell<bool>>,
    annotations: Rc<OnceCell<Arc<HashMap<String, TwigTypeDeclaration>>>>,
    sets: Rc<OnceCell<Rc<SetIndex>>>,
    variables: Rc<RefCell<Option<TemplateVariableMap>>>,
}

impl CallerFacts {
    fn new(root: &SyntaxNode) -> Self {
        Self {
            root: root.clone(),
            imports: Rc::default(),
            macro_references: Rc::default(),
            has_instanceof: Rc::default(),
            annotations: Rc::default(),
            sets: Rc::default(),
            variables: Rc::default(),
        }
    }

    fn annotations(&self) -> &Arc<HashMap<String, TwigTypeDeclaration>> {
        self.annotations
            .get_or_init(|| Arc::new(twig_type_declarations(&self.root)))
    }

    fn sets(&self) -> &Rc<SetIndex> {
        self.sets.get_or_init(|| Rc::new(set_index(&self.root)))
    }
}

#[derive(Default)]
pub(crate) struct CrossTemplateCache {
    pub search_results: RefCell<HashMap<String, Option<Type>>>,
    documents: RefCell<HashMap<String, CallerFacts>>,
    pub sites: RefCell<HashMap<String, Rc<Vec<crate::TemplateReference>>>>,
    pub callers: RefCell<crate::context::CallerTypes>,
    pub parents: RefCell<HashMap<String, Option<String>>>,
    pub blocks: RefCell<HashMap<String, Option<Rc<crate::CmsBlock>>>>,
    /// By read site and the hops left to reach its writers.
    pub extensions: RefCell<HashMap<(String, TextSize, u32), Option<Type>>>,
    pub configs: RefCell<HashMap<String, Option<Rc<crate::cms_config::ConfigTypes>>>>,
}

pub(crate) type GlobalTypeMap = Arc<HashMap<String, Type>>;

/// A single array-like or magic subclass makes every attribute plausible.
enum SubtypeAccess {
    Dynamic,
    Named(Vec<String>),
}

/// Maps Twig's attribute syntax onto the shared PHP semantic graph,
/// independent of LSP transport so every feature resolves the same target.
#[derive(Clone)]
pub struct PhpAccessResolver<'a> {
    pub(crate) invocation: Option<Rc<crate::macro_return::Invocation>>,
    pub(crate) scripts: crate::app_script::ScriptContexts,
    /// Literal result lists are shared only within one prepared Twig tree.
    pub(crate) aggregations: crate::script_repository::AggregationCache,
    pub(crate) live: bool,
    pub(crate) lenient: bool,
    pub(crate) cross: Rc<CrossTemplateCache>,
    pub php: Option<&'a PhpIndex>,
    pub twig: Option<&'a TwigIndexer>,
    snapshot: Arc<Snapshot>,
    prepared: Option<CallerFacts>,
    /// The context types of the prepared document by name: they do not
    /// depend on where a name is read.
    context_names: Rc<RefCell<HashMap<String, ContextName>>>,
    /// Cached template-input flags from fast short-circuit checks.
    input_flags: Rc<RefCell<HashMap<String, bool>>>,
    /// Template variables from PHP render calls for the prepared template.
    template_vars: Rc<RefCell<Option<TemplateVariableMap>>>,
    /// Workspace Twig globals by name, loaded once per resolver.
    globals: Rc<RefCell<Option<GlobalTypeMap>>>,
    pub(crate) member_cache: Arc<std::sync::RwLock<crate::php_members::MemberCache>>,
    definite: Rc<RefCell<HashMap<Type, bool>>>,
    /// What the templates around the prepared document provide.
    pub(crate) family: Rc<RefCell<Option<Rc<crate::undefined::Family>>>>,
    /// Types of assignments and loop targets in the prepared document,
    /// keyed by the declaration offset and variable name.
    pub(crate) bindings: Rc<RefCell<HashMap<(u32, String), Type>>>,
    /// Subclass access for this snapshot, keyed by lowercase class name.
    subtypes: Rc<RefCell<HashMap<String, Rc<SubtypeAccess>>>>,
}

impl<'a> PhpAccessResolver<'a> {
    pub(crate) fn template_names(&self, path: &str) -> Vec<String> {
        self.twig
            .map_or_else(|| template_names(path), |twig| twig.template_names(path))
    }

    pub fn new(php: Option<&'a PhpIndex>, twig: Option<&'a TwigIndexer>) -> Self {
        let snapshot = match php {
            Some(php) => php.semantic_snapshot(),
            None => Snapshot::new(0, &[]),
        };
        PhpAccessResolver {
            invocation: None,
            php,
            twig,
            snapshot,
            prepared: None,
            context_names: Rc::default(),
            input_flags: Rc::default(),
            template_vars: Rc::default(),
            scripts: Default::default(),
            aggregations: Default::default(),
            live: true,
            lenient: false,
            cross: Rc::default(),
            globals: Rc::default(),
            member_cache: php
                .and(twig)
                .map(|index| index.php_members.clone())
                .unwrap_or_default(),
            definite: Rc::default(),
            family: Rc::default(),
            bindings: Rc::default(),
            subtypes: Rc::default(),
        }
    }

    /// Completion, hover, definition and highlighting can use evidence
    /// from a subset of callers. A strict resolver must never share cached
    /// bindings with one that accepts partial evidence.
    pub fn for_suggestions(php: Option<&'a PhpIndex>, twig: Option<&'a TwigIndexer>) -> Self {
        Self {
            lenient: true,
            ..Self::new(php, twig)
        }
    }

    /// Disk index extraction must not persist a transient unsaved caller.
    pub(crate) fn for_indexing(mut self) -> Self {
        self.live = false;
        self
    }

    pub fn snapshot(&self) -> &Arc<Snapshot> {
        &self.snapshot
    }

    /// Prepares immutable document-wide facts consulted repeatedly while
    /// resolving one Twig tree.
    pub fn for_document(self, root: &SyntaxNode) -> Self {
        if self.is_prepared(root) {
            return self;
        }
        self.with_facts(CallerFacts::new(root))
    }

    pub(crate) fn caller_root(&self, twig: &TwigIndexer, path: &str) -> Option<SyntaxNode> {
        if let Some(facts) = self.cross.documents.borrow().get(path) {
            return Some(facts.root.clone());
        }
        twig.caller_root(path, self.live)
    }

    pub(crate) fn in_template(&self, path: &str, root: &SyntaxNode) -> Self {
        if self.is_prepared(root) {
            return self.clone();
        }
        let mut documents = self.cross.documents.borrow_mut();
        if let Some(facts) = documents.get(path)
            && &facts.root == root
        {
            return self.clone().with_facts(facts.clone());
        }
        let facts = CallerFacts::new(root);
        documents.insert(path.to_owned(), facts.clone());
        self.clone().with_facts(facts)
    }

    fn with_facts(mut self, facts: CallerFacts) -> Self {
        self.invocation = None;
        self.template_vars = facts.variables.clone();
        self.prepared = Some(facts);
        self.context_names = Rc::default();
        self.input_flags = Rc::default();
        self.family = Rc::default();
        self.bindings = Rc::default();
        self.aggregations = Rc::default();
        self
    }

    /// Only syntax is shared. Each invocation must infer its own argument types.
    pub(crate) fn macro_references(
        &self,
        path: &str,
        root: &SyntaxNode,
    ) -> Rc<Vec<crate::MacroReference>> {
        let collect = || Rc::new(crate::macros::macro_references_in_document(path, root));
        match self.prepared.as_ref().filter(|facts| facts.root == *root) {
            Some(facts) => facts.macro_references.get_or_init(collect).clone(),
            None => collect(),
        }
    }

    pub(crate) fn script_macro_reference(
        &self,
        path: &str,
        root: &SyntaxNode,
        callee: &SyntaxNode,
    ) -> Option<crate::MacroReference> {
        if !self.is_app_script(path) {
            return None;
        }
        let imports = || crate::macros::collect_macro_imports(path, root);
        if let Some(facts) = self.prepared.as_ref().filter(|facts| facts.root == *root) {
            facts
                .imports
                .get_or_init(imports)
                .call_reference(path, callee)
        } else {
            imports().call_reference(path, callee)
        }
    }

    /// Whether [`Self::for_document`] prepared this resolver for `root`.
    pub(crate) fn is_prepared(&self, root: &SyntaxNode) -> bool {
        self.prepared
            .as_ref()
            .is_some_and(|facts| &facts.root == root)
    }

    pub fn declarations_for(&self, root: &SyntaxNode) -> Arc<HashMap<String, TwigTypeDeclaration>> {
        self.prepared
            .as_ref()
            .filter(|facts| &facts.root == root)
            .map(|facts| facts.annotations().clone())
            .unwrap_or_else(|| Arc::new(twig_type_declarations(root)))
    }

    /// The `{% set %}` tags prepared by [`Self::for_document`] for `root`.
    pub(crate) fn prepared_sets(&self, root: &SyntaxNode) -> Option<Rc<SetIndex>> {
        self.prepared
            .as_ref()
            .filter(|facts| &facts.root == root)
            .map(|facts| facts.sets().clone())
    }

    pub(crate) fn sets_for(&self, root: &SyntaxNode) -> Rc<SetIndex> {
        self.prepared_sets(root)
            .unwrap_or_else(|| Rc::new(set_index(root)))
    }

    /// Non-nullable receivers only need a PHP type check in templates
    /// that use the instanceof test. Check the current tree once per request.
    fn has_instanceof(&self, root: &SyntaxNode) -> bool {
        let Some(facts) = self.prepared.as_ref().filter(|facts| &facts.root == root) else {
            return true;
        };
        *facts.has_instanceof.get_or_init(|| {
            twigquery::iterate_nodes(root, &[TWIG_FUNCTION_CALL]).any(|call| {
                crate::macros::direct_child(&call, TWIG_OPERAND)
                    .and_then(|operand| crate::macros::direct_child(&operand, TWIG_LITERAL_NAME))
                    .and_then(|name| name.child_token_of_kind(TK_WORD))
                    .is_some_and(|token| token.text() == "instanceof")
            })
        })
    }

    pub fn resolve_name(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        name_node: &SyntaxNode,
    ) -> Option<PhpMemberResolution> {
        let (_, resolution) = self.resolve_named_access(template_path, root, name_node)?;
        (!resolution.members.is_empty()).then_some(resolution)
    }

    /// Resolve the receiver once for providers that handle array keys as
    /// well as PHP members. Array keys have no corresponding PHP symbol.
    pub fn resolve_named_access(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        name_node: &SyntaxNode,
    ) -> Option<(SyntaxNode, PhpMemberResolution)> {
        if name_node.kind() != TWIG_LITERAL_NAME {
            return None;
        }
        let accessor = name_node.ancestors().skip(1).find(|current| {
            current.kind() == TWIG_ACCESSOR
                && accessor_member_name_node(current).as_ref() == Some(name_node)
        })?;
        let resolution = self.accessor_resolution(template_path, root, &accessor)?;
        Some((accessor, resolution))
    }

    pub fn resolve_accessor(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
    ) -> Option<PhpMemberResolution> {
        self.accessor_resolution(template_path, root, accessor)
            .filter(|resolution| !resolution.members.is_empty())
    }

    /// Enough information to distinguish a definitely missing PHP member
    /// from an unknown/dynamic Twig access. Arrays, collection-like objects,
    /// unresolved classes, broad object types and magic accessors are
    /// rejected to keep diagnostics low-noise.
    pub fn inspect_accessor(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
    ) -> Option<PhpMemberResolution> {
        self.accessor_resolution(template_path, root, accessor)
            .filter(|resolution| {
                let receiver = &resolution.receiver;
                *self
                    .definite
                    .borrow_mut()
                    .entry(receiver.clone())
                    .or_insert_with(|| definite_twig_object_receiver(&self.snapshot, receiver))
            })
            // A value declared as a base class may be one of its subclasses
            // at runtime: a member only they have is not a mistake.
            .filter(|resolution| {
                !resolution.members.is_empty()
                    || !self.subtype_has_member(&resolution.receiver, &resolution.name)
            })
    }

    /// Whether a known subclass of a class in `receiver` has the member
    /// `name`.
    fn subtype_has_member(&self, receiver: &Type, name: &str) -> bool {
        match receiver.kind() {
            TypeKind::Union | TypeKind::Intersection => receiver
                .arguments()
                .iter()
                .any(|member| self.subtype_has_member(member, name)),
            TypeKind::Object => {
                let class = receiver.name().trim_matches('\\');
                let access = self.subtype_access(class);
                let SubtypeAccess::Named(subtypes) = access.as_ref() else {
                    return true;
                };
                subtypes.iter().any(|subtype| {
                    !self
                        .php_members(&Type::named(subtype, Vec::new()), name)
                        .members
                        .is_empty()
                })
            }
            _ => false,
        }
    }

    fn subtype_access(&self, class: &str) -> Rc<SubtypeAccess> {
        let key = swlsp_textutil::lowercase(class);
        if let Some(known) = self.subtypes.borrow().get(&key) {
            return known.clone();
        }
        // Check the hierarchy edges first. A broad base such as Struct has
        // many subclasses, and resolving members can load their PHP graphs.
        let names = self.snapshot.subtype_names(class);
        let dynamic = names
            .iter()
            .any(|name| self.snapshot.is_subtype_of(name, "ArrayAccess"))
            || names
                .iter()
                .any(|name| twig_class_has_magic_access(&self.snapshot, name));
        let found = Rc::new(if dynamic {
            SubtypeAccess::Dynamic
        } else {
            SubtypeAccess::Named(names)
        });
        self.subtypes.borrow_mut().insert(key, found.clone());
        found
    }

    /// An access to a member of a value that can be null where nothing
    /// around it rules null out or tolerates it. Reported only for a
    /// receiver that is otherwise a definite object with that member.
    pub fn inspect_null_access(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
    ) -> Option<PhpMemberResolution> {
        let resolution = self.inspect_accessor(template_path, root, accessor)?;
        if resolution.members.is_empty()
            || !crate::inference::is_nullable(&resolution.receiver)
            || crate::narrowing::tolerates_null(accessor)
        {
            return None;
        }
        Some(resolution)
    }

    fn accessor_resolution(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
    ) -> Option<PhpMemberResolution> {
        let name_node = accessor_member_name_node(accessor)?;
        let name = name_node.text_string().trim().to_owned();
        let receiver = self.accessor_receiver_type(template_path, root, accessor);
        if receiver.is_unknown() {
            return None;
        }
        let mut members = self.php_members(&receiver, &name).members.clone();
        // The cache above is keyed by member, so apply call-specific
        // generics to the returned copy only.
        if matches!(name.as_str(), "search" | "get" | "result" | "getResult") {
            for member in &mut members {
                if let Some(ty) = self.script_result_type(
                    template_path,
                    root,
                    accessor,
                    &receiver,
                    &name,
                    &member.ty,
                ) {
                    member.ty = ty;
                }
            }
        }
        Some(PhpMemberResolution {
            name,
            name_node,
            receiver,
            members,
        })
    }

    pub fn accessor_receiver_type(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
    ) -> Type {
        if accessor.kind() != TWIG_ACCESSOR {
            return Type::unknown();
        }
        if loop_accessor_in_scope(accessor)
            && let Some(loop_type) = loop_context_type(self.php)
        {
            return loop_type;
        }
        let operands = direct_twig_children(accessor, TWIG_OPERAND);
        let Some(first) = operands.first() else {
            return Type::unknown();
        };
        self.expression_type(template_path, root, first_twig_child(first).as_ref())
    }

    /// Known array keys, including those present on only some branches.
    pub fn array_keys(&self, receiver: &Type) -> Vec<(String, Type)> {
        let mut keys = std::collections::BTreeSet::new();
        for ty in if receiver.kind() == TypeKind::Union {
            receiver.arguments()
        } else {
            std::slice::from_ref(receiver)
        } {
            if matches!(ty.kind(), TypeKind::ArrayShape | TypeKind::ObjectShape) {
                keys.extend(ty.fields().iter().map(|f| f.name.to_string()));
            }
        }
        Self::struct_keys(receiver, &mut keys);
        keys.into_iter()
            .map(|key| {
                let ty = self.attribute_type(receiver, &key);
                (key, ty)
            })
            .collect()
    }

    pub fn expression_type(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        node: Option<&SyntaxNode>,
    ) -> Type {
        let Some(node) = node else {
            return Type::unknown();
        };
        let Some(_level) = crate::inference::enter() else {
            return Type::unknown();
        };
        let value = self.unnarrowed_type(template_path, root, node);
        if matches!(
            node.kind(),
            TWIG_LITERAL_NAME | TWIG_ACCESSOR | TWIG_FUNCTION_CALL
        ) && crate::narrowing::has_enclosing_condition(node)
            && (crate::inference::is_nullable(&value) || self.has_instanceof(root))
        {
            return self.guarded_type(root, node, value);
        }
        value
    }

    pub(crate) fn unnarrowed_type(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        node: &SyntaxNode,
    ) -> Type {
        match node.kind() {
            TWIG_EXPRESSION | TWIG_OPERAND | TWIG_PARENTHESES_EXPRESSION => {
                self.expression_type(template_path, root, first_twig_child(node).as_ref())
            }
            TWIG_LITERAL_NAME => {
                let name = node.text_string().trim().to_owned();
                if let Some(local) = self.loop_variable_type(template_path, root, node, &name) {
                    return local;
                }
                if let Some(local) = self.local_name_type(template_path, root, node, &name) {
                    return local;
                }
                self.context_name_type(template_path, root, node, &name)
            }
            TWIG_ACCESSOR => {
                let Some(name_node) = accessor_member_name_node(node) else {
                    return Type::unknown();
                };
                if let Some(ty) = self.struct_extension_type(template_path, root, node) {
                    return ty;
                }
                let receiver = self.accessor_receiver_type(template_path, root, node);
                let text = name_node.text_string();
                let name = text.trim();
                if let Some(ty) =
                    self.cms_config_member_type(template_path, root, node, &receiver, name)
                {
                    return ty;
                }
                if name == "translated"
                    && let Some(shape) = self.translated_shape(&receiver)
                {
                    return shape;
                }
                let value = self.attribute_type(&receiver, name);
                let value = self
                    .script_result_type(template_path, root, node, &receiver, name, &value)
                    .unwrap_or(value);
                let value = if name == "data"
                    && let Some((_, data)) =
                        self.cms_data_for_slot(template_path, root, node, &receiver)
                {
                    if crate::inference::is_nullable(&value) {
                        Type::nullable(data)
                    } else {
                        data
                    }
                } else {
                    value
                };
                let value = self.framework_member_type(template_path, root, &receiver, name, value);
                // `a?.b` is null when `a` is.
                if crate::narrowing::is_null_safe(node)
                    && crate::inference::is_nullable(&receiver)
                    && !value.is_unknown()
                {
                    return Type::nullable(value);
                }
                value
            }
            TWIG_FUNCTION_CALL => {
                let operands = direct_twig_children(node, TWIG_OPERAND);
                let Some(first) = operands.first() else {
                    return Type::unknown();
                };
                let name_expression = first_twig_child(first);
                if let Some(callee) = &name_expression
                    && let Some(reference) =
                        self.script_macro_reference(template_path, root, callee)
                {
                    return self.cached_binding_type(root, reference.range.start(), "()", || {
                        self.script_macro_return(template_path, root, node, &reference)
                            .unwrap_or_else(Type::unknown)
                    });
                }
                if let Some(name_expression) = &name_expression
                    && name_expression.kind() == TWIG_LITERAL_NAME
                {
                    let text = name_expression.text_string();
                    let name = text.trim();
                    return self
                        .builtin_function_type(template_path, root, node, name)
                        .unwrap_or_else(|| self.twig_function_type(name));
                }
                if let Some(ty) = self.struct_extension_type(template_path, root, node) {
                    return ty;
                }
                let ty = self.expression_type(template_path, root, name_expression.as_ref());
                if ty.is_unknown()
                    && let Some(slot) = self.cms_get_slot_type(template_path, root, node)
                {
                    return slot;
                }
                ty
            }
            TWIG_FILTER => {
                let name = twigquery::filter_name(node).unwrap_or_default();
                self.builtin_filter_type(template_path, root, node, &name)
                    .unwrap_or_else(|| self.twig_filter_type(&name))
            }
            TWIG_INDEX_LOOKUP => self.index_lookup_type(template_path, root, node),
            TWIG_CONDITIONAL_EXPRESSION => self.conditional_type(template_path, root, node),
            TWIG_BINARY_EXPRESSION => self.binary_type(template_path, root, node),
            TWIG_UNARY_EXPRESSION => self.unary_type(template_path, root, node),
            TWIG_LITERAL_STRING => Type::string(),
            TWIG_LITERAL_NUMBER if node.text_string().contains('.') => Type::float(),
            TWIG_LITERAL_NUMBER => Type::int(),
            TWIG_LITERAL_BOOLEAN => Type::bool(),
            TWIG_LITERAL_NULL => Type::null(),
            TWIG_LITERAL_ARRAY => self.array_literal_type(template_path, root, node),
            TWIG_LITERAL_HASH => self.hash_literal_type(template_path, root, node),
            _ => Type::unknown(),
        }
    }

    /// The type of a name the template does not bind itself: a declared,
    /// rendered or global variable. A macro sees only its own annotations
    /// and the globals.
    pub(crate) fn context_name_type(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        node: &SyntaxNode,
        name: &str,
    ) -> Type {
        if let Some(ty) = self.script_variable_type(template_path, root, node, name) {
            return ty;
        }
        let in_macro = node
            .ancestors()
            .any(|ancestor| ancestor.kind() == TWIG_MACRO);
        if !in_macro {
            return self.root_name_type(template_path, root, name);
        }
        let annotated = self
            .declarations_for(root)
            .get(name)
            .map(|declaration| declaration.ty.clone());
        annotated.unwrap_or_else(|| self.global_type(name))
    }

    pub(crate) fn root_name_type(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        name: &str,
    ) -> Type {
        self.context_name(template_path, root, name).ty
    }

    /// The token collector has already excluded locals and isolated scopes.
    /// Keep the origin alongside the type so a global isn't confused with
    /// a parameter received from a controller or a calling template.
    pub fn is_template_input(&self, path: &str, root: &SyntaxNode, name: &str) -> bool {
        if name.is_empty() {
            return false;
        }
        let prepared = self.is_prepared(root);
        if prepared {
            if let Some(known) = self.context_names.borrow().get(name) {
                return known.input;
            }
            if let Some(&known) = self.input_flags.borrow().get(name) {
                return known;
            }
        }
        let annotations = self.declarations_for(root);
        let input = if annotations
            .get(name)
            .is_some_and(|d| !is_macro_declaration(root, d))
        {
            false
        } else if self
            .php
            .is_some_and(|php| self.rendered_variable_type(php, path, name).is_some())
        {
            true
        } else if !self.global_type(name).is_unknown() {
            false
        } else {
            self.has_inherited_name_type(path, root, name)
        };
        if prepared {
            self.input_flags.borrow_mut().insert(name.to_owned(), input);
        }
        input
    }

    fn context_name(&self, template_path: &str, root: &SyntaxNode, name: &str) -> ContextName {
        if name.is_empty() {
            return ContextName {
                ty: Type::unknown(),
                input: false,
            };
        }
        if !self.is_prepared(root) {
            return self.uncached_root_name(template_path, root, name);
        }
        if let Some(known) = self.context_names.borrow().get(name) {
            return known.clone();
        }
        let value = self.uncached_root_name(template_path, root, name);
        self.context_names
            .borrow_mut()
            .insert(name.to_owned(), value.clone());
        value
    }

    fn uncached_root_name(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        name: &str,
    ) -> ContextName {
        let annotations = self.declarations_for(root);
        // A local type hint by itself does not establish a caller.
        if let Some(declaration) = annotations
            .get(name)
            .filter(|d| !is_macro_declaration(root, d))
        {
            return ContextName {
                ty: declaration.ty.clone(),
                input: false,
            };
        }
        if let Some(php) = self.php
            && let Some(ty) = self.rendered_variable_type(php, template_path, name)
        {
            return ContextName { ty, input: true };
        }
        let global = self.global_type(name);
        if !global.is_unknown() {
            return ContextName {
                ty: global,
                input: false,
            };
        }
        let ty = self.inherited_name_type(template_path, root, name);
        ContextName {
            input: !ty.is_unknown(),
            ty,
        }
    }

    fn rendered_variable_type(
        &self,
        php: &PhpIndex,
        template_path: &str,
        name: &str,
    ) -> Option<Type> {
        self.rendered_variable_types(php, template_path)
            .get(name)
            .cloned()
    }

    pub(crate) fn rendered_variable_types(
        &self,
        php: &PhpIndex,
        template_path: &str,
    ) -> Rc<HashMap<String, Type>> {
        if let Some((cached_path, map)) = self.template_vars.borrow().as_ref()
            && cached_path == template_path
        {
            return map.clone();
        }
        let mut grouped: HashMap<String, Vec<Type>> = HashMap::new();
        for variable in php
            .twig_template_variables(&self.template_names(template_path))
            .unwrap_or_default()
        {
            if let Ok(value) = swlsp_php_types::parse(&variable.ty)
                && !value.is_unknown()
            {
                grouped.entry(variable.name).or_default().push(value);
            }
        }
        let map: HashMap<String, Type> = grouped
            .into_iter()
            .filter_map(|(var_name, values)| {
                let ty = union_known_types(values);
                (!ty.is_unknown()).then_some((var_name, ty))
            })
            .collect();
        let map = Rc::new(map);
        *self.template_vars.borrow_mut() = Some((template_path.to_owned(), map.clone()));
        map
    }

    /// The type of the Twig global `name`.
    pub(crate) fn global_type(&self, name: &str) -> Type {
        let Some(twig) = self.twig else {
            return match name {
                "app" => self.app_variable_type(),
                _ => Type::unknown(),
            };
        };
        let global = {
            if self.globals.borrow().is_none() {
                *self.globals.borrow_mut() = Some(twig.global_types());
            }
            self.globals
                .borrow()
                .as_ref()
                .and_then(|map| map.get(name))
                .cloned()
                .unwrap_or_else(Type::unknown)
        };
        if global.is_unknown() && name == "app" {
            return self.app_variable_type();
        }
        global
    }

    pub(crate) fn twig_function_type(&self, name: &str) -> Type {
        let Some(twig) = self.twig else {
            return Type::unknown();
        };
        if name.is_empty() {
            return Type::unknown();
        }
        let mut values = Vec::new();
        for definition in twig.get_twig_function(name).unwrap_or_default() {
            values.extend(self.callback_return_types(&definition.file_path, &definition.method));
        }
        union_known_types(values)
    }

    pub(crate) fn twig_filter_type(&self, name: &str) -> Type {
        let Some(twig) = self.twig else {
            return Type::unknown();
        };
        if name.is_empty() {
            return Type::unknown();
        }
        let mut values = Vec::new();
        for definition in twig.get_twig_filter(name).unwrap_or_default() {
            values.extend(self.callback_return_types(&definition.file_path, &definition.method));
        }
        union_known_types(values)
    }

    fn callback_return_types(&self, path: &str, callback: &str) -> Vec<Type> {
        if self.php.is_none() {
            return Vec::new();
        }
        let method_name = callback_method_name(callback);
        if method_name.is_empty() {
            return Vec::new();
        }
        let members = MemberResolver::new(&self.snapshot);
        let mut result = Vec::new();
        for symbol in self.snapshot.symbols_in(path) {
            if !symbol.is_class_like() || !is_semantic_twig_extension_class(&self.snapshot, &symbol)
            {
                continue;
            }
            for member in members.methods(
                &Type::named(&symbol.fully_qualified, Vec::new()),
                method_name,
            ) {
                if !member.ty.is_unknown() {
                    result.push(member.ty);
                }
            }
        }
        if !result.is_empty() {
            return result;
        }
        let receiver = callback_receiver_class(callback);
        if receiver.is_empty() {
            return Vec::new();
        }
        for class in self.snapshot.classes(&receiver) {
            for member in members.methods(
                &Type::named(&class.fully_qualified, Vec::new()),
                method_name,
            ) {
                if !member.ty.is_unknown() {
                    result.push(member.ty);
                }
            }
        }
        result
    }

    /// The method declarations a registered Twig callback points at.
    pub(crate) fn callback_method_symbols(&self, path: &str, callback: &str) -> Vec<Symbol> {
        let Some(php) = self.php else {
            return Vec::new();
        };
        let method_name = callback_method_name(callback);
        if method_name.is_empty() {
            return Vec::new();
        }
        let receiver = callback_receiver_class(callback);
        if !receiver.is_empty() {
            return php.find_methods(&receiver, method_name);
        }
        let mut seen = HashSet::new();
        let mut result = Vec::new();
        for class in self.snapshot.symbols_in(path) {
            if !class.is_class_like() {
                continue;
            }
            for method in php.find_methods(&class.fully_qualified, method_name) {
                if seen.insert(method.id.clone()) {
                    result.push(method);
                }
            }
        }
        result
    }

    /// The key and element types a value exposes in a Twig for loop.
    pub fn iterable_types(&self, value: &Type) -> (Type, Type) {
        match value.kind() {
            TypeKind::Array | TypeKind::Iterable if value.argument_count() == 2 => {
                return (value.argument(0), value.argument(1));
            }
            TypeKind::List if value.argument_count() == 1 => {
                return (Type::int(), value.argument(0));
            }
            TypeKind::ArrayShape => {
                if let Some(item) = self.config_map_item(value) {
                    return (Type::string(), item);
                }
                let values = value
                    .fields()
                    .iter()
                    .map(|field| field.ty.clone())
                    .collect();
                return (Type::array_key(), union_known_types(values));
            }
            TypeKind::Object => {
                if let Some(collection) =
                    crate::script_repository::search_collection(&self.snapshot, value)
                {
                    return self.iterable_types(collection);
                }
                // A collection can bind or reorder its iterator's type arguments
                // anywhere along the PHPDoc extends/implements chain.
                let types = swlsp_php_resolver::iterable_types(value, self.snapshot.relations());
                if !types.1.is_unknown() || value.argument_count() == 0 {
                    return types;
                }
                // Preserve explicitly typed traversables without a generic parent.
                if self.twig_traversable_object(value) {
                    match value.arguments() {
                        [element] => return (Type::array_key(), element.clone()),
                        [key, element] => return (key.clone(), element.clone()),
                        _ => {}
                    }
                }
            }
            TypeKind::Union | TypeKind::Intersection => {
                let mut keys = Vec::new();
                let mut values = Vec::new();
                for member in value.arguments() {
                    let (key, element) = self.iterable_types(member);
                    if !key.is_unknown() {
                        keys.push(key);
                    }
                    if !element.is_unknown() {
                        values.push(element);
                    }
                }
                return (union_known_types(keys), union_known_types(values));
            }
            _ => {}
        }
        (Type::unknown(), Type::unknown())
    }

    fn twig_traversable_object(&self, value: &Type) -> bool {
        let name = value.name().trim_matches('\\');
        if name.is_empty() {
            return false;
        }
        ["Traversable", "Iterator", "IteratorAggregate"]
            .iter()
            .any(|target| self.snapshot.is_subtype_of(name, target))
    }
}

fn definite_twig_object_receiver(snapshot: &Snapshot, receiver: &Type) -> bool {
    if receiver.is_unknown() {
        return false;
    }
    let mut found_object = false;
    fn inspect(snapshot: &Snapshot, value: &Type, found_object: &mut bool) -> bool {
        match value.kind() {
            TypeKind::Null => true,
            TypeKind::Union | TypeKind::Intersection => value
                .arguments()
                .iter()
                .all(|argument| inspect(snapshot, argument, found_object)),
            TypeKind::Object => {
                let name = value.name().trim_matches('\\');
                if name.is_empty()
                    || snapshot.class_views(name).is_empty()
                    || eq_ignore_case(name, "stdClass")
                    || snapshot.is_subtype_of(name, "ArrayAccess")
                    || snapshot.is_subtype_of(name, "Traversable")
                    || snapshot.is_subtype_of(name, "Iterator")
                    || snapshot.is_subtype_of(name, "IteratorAggregate")
                    || twig_class_has_magic_access(snapshot, name)
                {
                    return false;
                }
                *found_object = true;
                true
            }
            _ => false,
        }
    }
    inspect(snapshot, receiver, &mut found_object) && found_object
}

fn twig_class_has_magic_access(snapshot: &Snapshot, class_name: &str) -> bool {
    let members = MemberResolver::new(snapshot);
    let receiver = Type::named(class_name, Vec::new());
    // Only the presence of a method matters, not its signature or return type.
    ["__get", "__call"]
        .iter()
        .any(|name| !members.visit_method_ids(&receiver, name, |_| false))
}

pub fn resolve_php_members(
    snapshot: &Snapshot,
    receiver: &Type,
    name: &str,
) -> Vec<ResolvedMember> {
    if receiver.is_unknown() || name.is_empty() {
        return Vec::new();
    }
    let resolver = MemberResolver::new(snapshot);
    let mut result = Vec::new();
    let mut push = |members: Vec<ResolvedMember>| {
        for member in members {
            let symbol = &member.symbol;
            if symbol.visibility == Visibility::Public && !symbol.flags.has(Flags::STATIC) {
                result.push(member);
            }
        }
    };
    push(resolver.properties(receiver, name));
    push(resolver.constants(receiver, name));
    push(resolver.methods(receiver, name));
    if name.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) {
        for prefix in ["get", "is", "has"] {
            let candidate = format!("{prefix}{name}");
            for member in resolver.methods(receiver, &candidate) {
                let symbol = &member.symbol;
                if symbol.visibility == Visibility::Public
                    && !symbol.flags.has(Flags::STATIC)
                    && eq_ignore_case(&twig_attribute_name(&symbol.name), name)
                {
                    result.push(member);
                }
            }
        }
    }
    crate::script_repository::specialize_result_members(snapshot, receiver, &mut result);
    result
}

pub fn resolve_php_member_type(snapshot: &Snapshot, receiver: &Type, name: &str) -> Type {
    member_type(
        snapshot,
        receiver,
        &resolve_php_members(snapshot, receiver, name),
    )
}

pub(crate) fn member_type(
    snapshot: &Snapshot,
    receiver: &Type,
    members: &[ResolvedMember],
) -> Type {
    let values = members
        .iter()
        .map(|member| {
            resolve_relative_twig_member_type(snapshot, receiver, &member.symbol, &member.ty)
        })
        .filter(|value| !value.is_unknown())
        .collect();
    union_known_types(values)
}

fn resolve_relative_twig_member_type(
    snapshot: &Snapshot,
    receiver: &Type,
    symbol: &Symbol,
    value: &Type,
) -> Type {
    match value.kind() {
        TypeKind::SelfType | TypeKind::Static => receiver.clone(),
        TypeKind::Parent => {
            let Some(container) = snapshot.symbol(&symbol.container) else {
                return Type::unknown();
            };
            match container.extends().first() {
                Some(parent) => Type::named(parent, Vec::new()),
                None => Type::unknown(),
            }
        }
        TypeKind::Union => union_known_types(
            value
                .arguments()
                .iter()
                .map(|argument| {
                    resolve_relative_twig_member_type(snapshot, receiver, symbol, argument)
                })
                .collect(),
        ),
        TypeKind::Intersection => Type::intersection(
            value
                .arguments()
                .iter()
                .map(|argument| {
                    resolve_relative_twig_member_type(snapshot, receiver, symbol, argument)
                })
                .collect::<Vec<_>>(),
        ),
        _ => value.clone(),
    }
}

/// The Twig attribute name of a PHP getter/isser/hasser (`getName` →
/// `name`).
pub fn twig_attribute_name(method: &str) -> String {
    for prefix in ["get", "is", "has"] {
        let bytes = method.as_bytes();
        if bytes.len() <= prefix.len()
            || !bytes[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
        {
            continue;
        }
        // Only an ASCII upper-case letter after the prefix starts a valid
        // attribute name.
        let next = bytes[prefix.len()];
        if !next.is_ascii_uppercase() {
            continue;
        }
        let suffix = &method[prefix.len()..];
        return format!("{}{}", suffix[..1].to_ascii_lowercase(), &suffix[1..]);
    }
    String::new()
}

/// Type and documentation metadata declared in a Twig template through a
/// types tag or the portable `@var` compatibility syntax.
#[derive(Clone, Debug, PartialEq)]
pub struct TwigTypeDeclaration {
    pub name_range: TextRange,
    pub ty: Type,
    pub optional: bool,
    pub documentation: String,
    pub from_types_tag: bool,
}

/// Whether `declaration` was written inside a `{% macro %}` block and
/// therefore does not describe a top-level template variable.
fn is_macro_declaration(root: &SyntaxNode, declaration: &TwigTypeDeclaration) -> bool {
    root.node_at(declaration.name_range.start())
        .is_some_and(|node| {
            node.ancestors()
                .any(|ancestor| ancestor.kind() == TWIG_MACRO)
        })
}

/// Twig's native types tag together with the portable
/// `{# @var variable \Fully\Qualified\Type #}` form.
pub fn twig_type_declarations(root: &SyntaxNode) -> HashMap<String, TwigTypeDeclaration> {
    let mut result = HashMap::new();
    for comment in twigquery::iterate_nodes(root, &[TWIG_COMMENT]) {
        let text = comment.text_string();
        let mut source = text.as_str();
        while let Some(index) = source.find("@var") {
            source = &source[index + "@var".len()..];
            let line = match source.find(['\r', '\n', '#']) {
                Some(end) => &source[..end],
                None => source,
            };
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() >= 2 {
                let (mut name, mut type_name) = (fields[0], fields[1]);
                let type_first = fields[1].starts_with('$')
                    || twig_var_annotation_type_first(fields[0], fields[1]);
                if type_first {
                    (name, type_name) = (fields[1], fields[0]);
                }
                let name = name.strip_prefix('$').unwrap_or(name);
                let type_name = type_name.strip_prefix('\\').unwrap_or(type_name);
                if let Some(value) = parse_twig_annotation_type(type_name)
                    && !value.is_unknown()
                    && !name.is_empty()
                {
                    // The name may be the second field, with an optional `$`.
                    let tail = if type_first {
                        line.trim_start().trim_start_matches(fields[0]).trim_start()
                    } else {
                        line.trim_start()
                    };
                    let offset = line.len() - tail.strip_prefix('$').unwrap_or(tail).len();
                    let start = comment.text_range().start()
                        + TextSize::from((text.len() - source.len() + offset) as u32);
                    result.insert(
                        name.to_owned(),
                        TwigTypeDeclaration {
                            name_range: TextRange::at(start, TextSize::of(name)),
                            ty: value,
                            optional: false,
                            documentation: String::new(),
                            from_types_tag: false,
                        },
                    );
                }
            }
            match source.find(['\r', '\n']) {
                Some(end) => source = &source[end + 1..],
                None => break,
            }
        }
    }
    for declaration in types_tag_declarations(root.text_string().as_bytes()) {
        if declaration.name.is_empty() || declaration.ty.is_empty() {
            continue;
        }
        if let Some(value) = parse_twig_annotation_type(&declaration.ty)
            && !value.is_unknown()
        {
            result.insert(
                declaration.name,
                TwigTypeDeclaration {
                    name_range: declaration.name_range,
                    ty: value,
                    optional: declaration.optional,
                    documentation: declaration.documentation,
                    from_types_tag: true,
                },
            );
        }
    }
    result
}

/// The type-only view used by inference consumers.
pub fn twig_type_annotations(root: &SyntaxNode) -> HashMap<String, Type> {
    twig_type_declarations(root)
        .into_iter()
        .map(|(name, declaration)| (name, declaration.ty))
        .collect()
}

/// Twig tooling treats the postfix `T[]` annotation spelling as a list,
/// while PHPDoc models it as an array with an array-key.
pub fn parse_twig_annotation_type(source: &str) -> Option<Type> {
    let mut source = source.trim();
    let mut list_depth = 0;
    while let Some(stripped) = source.strip_suffix("[]") {
        list_depth += 1;
        source = stripped.trim();
    }
    let mut value = swlsp_php_types::parse(source).ok()?;
    for _ in 0..list_depth {
        value = Type::list(value);
    }
    Some(NameContext::new("").resolve_type(&value))
}

pub(crate) fn twig_var_annotation_type_first(first: &str, second: &str) -> bool {
    if first.starts_with('\\')
        || first.contains('\\')
        || first.contains(['|', '&', '?', '[', ']', '<', '>'])
    {
        return true;
    }
    crate::php_usage::is_non_class_twig_type(first)
        && !crate::php_usage::is_non_class_twig_type(second)
}

use swlsp_twig_model::accessor_member_name_node;

pub(crate) fn direct_twig_children(node: &SyntaxNode, kind: Kind) -> Vec<SyntaxNode> {
    node.children()
        .filter(|child| child.kind() == kind)
        .collect()
}

pub(crate) fn first_twig_child(node: &SyntaxNode) -> Option<SyntaxNode> {
    node.children().next()
}

pub(crate) fn union_known_types(values: Vec<Type>) -> Type {
    let mut seen = HashSet::with_capacity(values.len());
    let mut result = Vec::with_capacity(values.len());
    for value in values {
        if value.is_unknown() || value.kind() == TypeKind::Error {
            continue;
        }
        if !seen.insert(value.key().into_owned()) {
            continue;
        }
        result.push(value);
    }
    match result.len() {
        0 => Type::unknown(),
        1 => result.pop().expect("one value"),
        _ => Type::union(result),
    }
}

pub(crate) fn build_global_type_map(globals: Vec<crate::Global>) -> HashMap<String, Type> {
    let mut grouped: HashMap<String, Vec<Type>> = HashMap::new();
    for global in globals {
        // An untyped global still supplies a name, even in an isolated include.
        let values = grouped.entry(global.name).or_default();
        if let Ok(value) = swlsp_php_types::parse(&global.ty) {
            values.push(value);
        }
    }
    grouped
        .into_iter()
        .map(|(name, values)| (name, union_known_types(values)))
        .collect()
}

fn callback_receiver_class(callback: &str) -> String {
    let Some(index) = callback.rfind("::") else {
        return String::new();
    };
    let receiver = &callback[..index];
    let receiver = receiver.strip_prefix('\\').unwrap_or(receiver);
    let receiver = receiver.strip_suffix("::class").unwrap_or(receiver);
    match swlsp_textutil::lowercase(receiver).as_str() {
        "" | "self" | "static" | "parent" | "self::class" | "static::class" => String::new(),
        _ => receiver.to_owned(),
    }
}

fn is_semantic_twig_extension_class(snapshot: &Snapshot, class: &Symbol) -> bool {
    if class
        .extends()
        .iter()
        .chain(class.implements())
        .any(|parent| {
            matches!(
                last_name_part(parent),
                "AbstractExtension"
                    | "ExtensionInterface"
                    | "Twig_Extension"
                    | "Twig_ExtensionInterface"
            )
        })
    {
        return true;
    }
    [
        "Twig\\Extension\\AbstractExtension",
        "Twig\\Extension\\ExtensionInterface",
        "Twig_Extension",
        "Twig_ExtensionInterface",
    ]
    .iter()
    .any(|target| snapshot.is_subtype_of(&class.fully_qualified, target))
}
