//! Types that reach a template from other templates: the values an
//! `include`, an `embed` or the response of an app script passes, the
//! context of the templates that include or extend it, variables its parent
//! assigns, and macro arguments at their call sites.
//!
//! Other templates are read from disk through the reference index; a hop
//! limit keeps chains of includes and cycles bounded.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::SystemTime;

use crate::path::clean;
use swlsp_parser_twig::query as twigquery;
pub(crate) use swlsp_parser_twig::query::call_argument;
use swlsp_parser_twig::syntax::*;
use swlsp_php_types::Type;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt as _, TextRange};

use crate::inference::{SetBinding, all_known, macro_parameter_names};
use crate::macros::{MacroReferenceRole, direct_child, function_name_operand};
use crate::php_access::{PhpAccessResolver, direct_twig_children, first_twig_child};
use crate::reference::TemplateReferenceKind;
use crate::template_variable::{
    direct_function_hash, direct_with_hash, has_token, include_function_propagates_context,
};

/// Multiple paths through an inheritance graph often converge on the same
/// caller. Keep results within a suggestion request, including the remaining
/// traversal budget so a longer path cannot hide a type on a shorter one.
pub(crate) type CallerTypes = std::collections::HashMap<(String, String, u32), Type>;

/// How many templates a type may be followed through.
const MAX_HOPS: u32 = 3;
/// More referencing sites than this are not followed: a template used that
/// widely gets no single type from its users.
pub(crate) const MAX_SITES: usize = 8;
/// Parsed templates kept per thread.
const CACHED_TEMPLATES: usize = 128;

thread_local! {
    static HOPS: Cell<u32> = const { Cell::new(0) };
    static TEMPLATES: RefCell<Vec<CachedTemplate>> = const { RefCell::new(Vec::new()) };
}

struct CachedTemplate {
    path: String,
    modified: Option<SystemTime>,
    size: u64,
    root: SyntaxNode,
}

/// One step into another template; dropping it steps back.
pub(crate) struct Hop;

pub(crate) fn hop() -> Option<Hop> {
    HOPS.with(|hops| {
        if hops.get() >= MAX_HOPS {
            return None;
        }
        hops.set(hops.get() + 1);
        Some(Hop)
    })
}

/// The hops already taken. Results cut short by the limit differ by it.
pub(crate) fn hop_depth() -> u32 {
    HOPS.get()
}

impl Drop for Hop {
    fn drop(&mut self) {
        HOPS.with(|hops| hops.set(hops.get().saturating_sub(1)));
    }
}

/// The tree of the template at `path` as it is on disk.
pub(crate) fn load_template(path: &str) -> Option<SyntaxNode> {
    let metadata = std::fs::metadata(path).ok()?;
    let (modified, size) = (metadata.modified().ok(), metadata.len());
    TEMPLATES.with(|templates| {
        let mut templates = templates.borrow_mut();
        if let Some(index) = templates.iter().position(|cached| cached.path == path) {
            let cached = templates.remove(index);
            if cached.modified == modified && cached.size == size {
                let root = cached.root.clone();
                templates.push(cached);
                return Some(root);
            }
        }
        let source = std::fs::read_to_string(path).ok()?;
        let root = swlsp_parser_twig::parse(&source).root();
        if templates.len() >= CACHED_TEMPLATES {
            templates.remove(0);
        }
        templates.push(CachedTemplate {
            path: path.to_owned(),
            modified,
            size,
            root: root.clone(),
        });
        Some(root)
    })
}

/// The node of `kinds` that covers `range` most closely.
pub(crate) fn node_at(
    root: &SyntaxNode,
    range: TextRange,
    kinds: &[swlsp_syntax::Kind],
) -> Option<SyntaxNode> {
    if !root.text_range().contains_range(range) {
        return None;
    }
    let start = match root.covering_element(range) {
        rowan::NodeOrToken::Node(node) => node,
        rowan::NodeOrToken::Token(token) => token.parent()?,
    };
    start.ancestors().find(|node| kinds.contains(&node.kind()))
}

/// The innermost node at `offset`.
pub(crate) fn node_at_offset(
    root: &SyntaxNode,
    offset: swlsp_syntax::TextSize,
) -> Option<SyntaxNode> {
    root.token_at_offset(offset).right_biased()?.parent()
}

/// The comment that marks a template as a parent only, never rendered
/// itself.
pub const ABSTRACT_TEMPLATE_MARKER: &str = "@twigstan-abstract";

/// Whether the template at `path` is marked abstract.
pub fn template_file_is_abstract(path: &str) -> bool {
    load_template(path).is_some_and(|root| template_is_abstract(&root))
}

/// Whether a comment of the template marks it abstract.
pub fn template_is_abstract(root: &SyntaxNode) -> bool {
    twigquery::iterate_nodes(root, &[TWIG_COMMENT])
        .any(|comment| comment.text_string().contains(ABSTRACT_TEMPLATE_MARKER))
}

/// The tags and calls that render another template.
const INCLUDE_KINDS: &[swlsp_syntax::Kind] = &[
    TWIG_INCLUDE,
    SHOPWARE_TWIG_SW_INCLUDE,
    TWIG_EMBED,
    TWIG_FUNCTION_CALL,
    TWIG_EXTENDS,
    SHOPWARE_TWIG_SW_EXTENDS,
];

/// The value passed at a rendering site. A dynamic hash or an excluded
/// name has no statically traceable value.
pub(crate) enum Provided {
    Expression(SyntaxNode),
    /// A shorthand key reads the variable of the same name where it stands.
    Shorthand(SyntaxNode),
    Context,
    Child,
}

pub(crate) struct ParentAssignment {
    pub path: String,
    pub root: SyntaxNode,
    pub binding: SetBinding,
    pub ty: Type,
}

impl PhpAccessResolver<'_> {
    /// The type of `name` where `anchor` stands in its template, as if the
    /// name were read there.
    pub fn name_type_at(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        anchor: &SyntaxNode,
        name: &str,
    ) -> Type {
        if let Some(local) = self.loop_variable_type(template_path, root, anchor, name) {
            return local;
        }
        if let Some(local) = self.local_name_type(template_path, root, anchor, name) {
            return local;
        }
        self.context_name_type(template_path, root, anchor, name)
    }

    /// The type `name` gets from the templates around this one: a variable
    /// its parent assigns, or what every template that includes or extends
    /// it provides. Only interactive suggestions may skip unknown callers.
    pub(crate) fn inherited_name_type(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        name: &str,
    ) -> Type {
        let Some(twig) = self.twig else {
            return Type::unknown();
        };
        if let Some(slot) = self.cms_slot_type(template_path, name) {
            return slot;
        }
        let Some(_hop) = hop() else {
            return Type::unknown();
        };
        let depth = hop_depth();
        if let Some(cached) = self.cached_caller_type(template_path, name, depth) {
            return cached;
        }
        let value = self.caller_type(twig, template_path, root, name, false);
        self.cross.callers.borrow_mut().insert(
            (template_path.to_owned(), name.to_owned(), depth),
            value.clone(),
        );
        value
    }

    /// Whether `name` receives a known type from the surrounding templates.
    /// In lenient mode this stops at the first caller that supplies a known
    /// type instead of resolving and unioning every caller.
    pub(crate) fn has_inherited_name_type(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        name: &str,
    ) -> bool {
        if !self.lenient {
            return !self
                .inherited_name_type(template_path, root, name)
                .is_unknown();
        }
        let Some(twig) = self.twig else {
            return false;
        };
        if let Some(slot) = self.cms_slot_type(template_path, name) {
            return !slot.is_unknown();
        }
        let Some(_hop) = hop() else {
            return false;
        };
        let depth = hop_depth();
        if let Some(cached) = self.cached_caller_type(template_path, name, depth) {
            return !cached.is_unknown();
        }
        let value = self.caller_type(twig, template_path, root, name, true);
        if value.is_unknown() {
            // All callers were checked and none provided a type; safe to memoize.
            self.cross
                .callers
                .borrow_mut()
                .insert((template_path.to_owned(), name.to_owned(), depth), value);
            return false;
        }
        true
    }

    fn cached_caller_type(&self, template_path: &str, name: &str, depth: u32) -> Option<Type> {
        let callers = self.cross.callers.borrow();
        if let Some(ty) = callers.get(&(template_path.to_owned(), name.to_owned(), depth)) {
            return Some(ty.clone());
        }
        for shallower in 1..depth {
            if callers
                .get(&(template_path.to_owned(), name.to_owned(), shallower))
                .is_some_and(Type::is_unknown)
            {
                return Some(Type::unknown());
            }
        }
        None
    }

    fn caller_type(
        &self,
        twig: &crate::TwigIndexer,
        template_path: &str,
        root: &SyntaxNode,
        name: &str,
        stop_on_first: bool,
    ) -> Type {
        if let Some(assigned) = self.parent_assignment(template_path, root, name) {
            return assigned.ty;
        }
        let sites = self.caller_sites(twig, template_path);
        if sites.is_empty() || sites.len() > MAX_SITES {
            return Type::unknown();
        }
        let own_path = clean(template_path);
        let mut values = Vec::new();
        for site in sites.iter() {
            let other_root = if clean(&site.file_path) == own_path {
                Some(root.clone())
            } else {
                self.caller_root(twig, &site.file_path)
            };
            let value = other_root.and_then(|other_root| {
                let tag = Self::caller_tag(&other_root, site)?;
                let other = self.in_template(&site.file_path, &other_root);
                let provided = other.provided_value(&other_root, &tag, name)?;
                Some(other.provided_type(&site.file_path, &other_root, &tag, name, &provided))
            });
            if let Some(value) = value.filter(|ty| !ty.is_unknown()) {
                if stop_on_first {
                    return value;
                }
                values.push(value);
            } else if !self.lenient {
                return Type::unknown();
            }
        }
        all_known(values)
    }

    pub(crate) fn caller_tag(
        root: &SyntaxNode,
        site: &crate::TemplateReference,
    ) -> Option<SyntaxNode> {
        node_at(root, site.range, INCLUDE_KINDS)
    }

    pub(crate) fn caller_sites(
        &self,
        twig: &crate::TwigIndexer,
        template_path: &str,
    ) -> Rc<Vec<crate::TemplateReference>> {
        if let Some(sites) = self.cross.sites.borrow().get(template_path) {
            return sites.clone();
        }
        let references = twig
            .caller_references(&twig.template_names(template_path), self.live)
            .unwrap_or_default();
        let mut sites: Vec<_> = references
            .into_iter()
            .filter(|reference| {
                matches!(
                    reference.kind,
                    TemplateReferenceKind::Include
                        | TemplateReferenceKind::Embed
                        | TemplateReferenceKind::Extends
                ) || is_script_render(twig, reference)
            })
            .collect();
        // A pattern can also happen to match a statically included helper
        // (e.g. cms-section-block-container). Prefer its explicit callers.
        if sites.iter().any(|s| !s.template.contains('*')) {
            sites.retain(|s| !s.template.contains('*'));
        }
        let sites = Rc::new(sites);
        self.cross
            .sites
            .borrow_mut()
            .insert(template_path.to_owned(), sites.clone());
        sites
    }

    /// What the tag or call `tag`, which renders another template, provides
    /// for `name` there.
    pub(crate) fn provided_type(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        tag: &SyntaxNode,
        name: &str,
        value: &Provided,
    ) -> Type {
        match value {
            Provided::Child => {
                let assigned = self.top_level_assigned_type(template_path, root, name);
                if !assigned.is_unknown() {
                    return assigned;
                }
                self.root_name_type(template_path, root, name)
            }
            Provided::Expression(value) => self.expression_type(template_path, root, Some(value)),
            Provided::Shorthand(key) => self.name_type_at(template_path, root, key, name),
            Provided::Context => self.name_type_at(template_path, root, tag, name),
        }
    }

    pub(crate) fn provided_value(
        &self,
        root: &SyntaxNode,
        tag: &SyntaxNode,
        name: &str,
    ) -> Option<Provided> {
        let (hash, has_with, passes_context) = match tag.kind() {
            TWIG_EXTENDS | SHOPWARE_TWIG_SW_EXTENDS => return Some(Provided::Child),
            TWIG_FUNCTION_CALL => {
                let callee = twigquery::function_name(tag).unwrap_or_default();
                if !matches!(callee.as_str(), "include" | "sw_include") {
                    let argument = self
                        .render_arguments(root, tag)?
                        .into_iter()
                        .find(|argument| argument.name == name)?;
                    return Some(match argument.value {
                        Some(value) => Provided::Expression(value),
                        None => Provided::Shorthand(argument.key),
                    });
                }
                let arguments = direct_child(tag, TWIG_ARGUMENTS)
                    .map(|arguments| twigquery::list_items(&arguments).count())
                    .unwrap_or_default();
                let hash = direct_function_hash(tag);
                // A second argument that is no literal hash is not followed.
                let has_with = arguments > 1 && hash.is_some();
                if arguments > 1 && hash.is_none() && !has_named_second(tag) {
                    return None;
                }
                (hash, has_with, include_function_propagates_context(tag))
            }
            _ => {
                let header = match tag.kind() {
                    TWIG_EMBED => direct_child(tag, TWIG_EMBED_STARTING_BLOCK)?,
                    _ => tag.clone(),
                };
                let with = direct_child(&header, TWIG_INCLUDE_WITH);
                let hash = direct_with_hash(&header);
                if with.is_some() && hash.is_none() {
                    // `with variable`: not followed.
                    return None;
                }
                (hash, with.is_some(), !has_token(&header, TK_ONLY))
            }
        };
        if has_with && let Some(value) = hash.as_ref().and_then(|hash| hash_value(hash, name)) {
            return Some(Provided::Expression(value));
        }
        passes_context.then_some(Provided::Context)
    }

    pub(crate) fn render_arguments(
        &self,
        root: &SyntaxNode,
        call: &SyntaxNode,
    ) -> Option<Vec<crate::HashArgument>> {
        crate::app_script::render_arguments(call, &self.sets_for(root))
    }

    /// The type of the last assignment to `name` at the top level of the
    /// document: what a child template assigns before its parent renders.
    fn top_level_assigned_type(&self, template_path: &str, root: &SyntaxNode, name: &str) -> Type {
        self.top_level_binding(root, name)
            .map_or_else(Type::unknown, |binding| {
                self.binding_type(template_path, root, name, &binding)
            })
    }

    pub(crate) fn top_level_binding(&self, root: &SyntaxNode, name: &str) -> Option<SetBinding> {
        root.children().find(|child| child.kind() == TWIG_SET)?;
        let sets = self.sets_for(root);
        sets.get(name)?
            .iter()
            .rev()
            .find(|binding| binding.set.parent().as_ref() == Some(root))
            .cloned()
    }

    /// Follow the same unambiguous parent assignments for types and origins.
    pub(crate) fn parent_assignment(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        name: &str,
    ) -> Option<ParentAssignment> {
        let twig = self.twig?;
        let path = self.parent_path(twig, template_path, root)?;
        let _hop = hop()?;
        let root = self.caller_root(twig, &path)?;
        let other = self.in_template(&path, &root);
        if let Some(binding) = other.top_level_binding(&root, name) {
            let ty = other.binding_type(&path, &root, name, &binding);
            if !ty.is_unknown() {
                return Some(ParentAssignment {
                    path,
                    root,
                    binding,
                    ty,
                });
            }
        }
        other.parent_assignment(&path, &root, name)
    }

    fn parent_path(
        &self,
        twig: &crate::TwigIndexer,
        template_path: &str,
        root: &SyntaxNode,
    ) -> Option<String> {
        if let Some(cached) = self.cross.parents.borrow().get(template_path) {
            cached.clone()
        } else {
            let resolved = root
                .children()
                .find(|child| matches!(child.kind(), TWIG_EXTENDS | SHOPWARE_TWIG_SW_EXTENDS))
                .and_then(|extends| {
                    let parent_name = direct_child(&extends, TWIG_EXPRESSION)
                        .and_then(|expression| first_twig_child(&expression))
                        .filter(|parent| parent.kind() == TWIG_LITERAL_STRING)
                        .and_then(|parent| twigquery::string_value(&parent))?;
                    let parents = twig
                        .get_twig_files_for_reference(Some(&extends), &parent_name)
                        .unwrap_or_default();
                    // An ambiguous parent (the same name in several bundles) is not
                    // followed.
                    let [parent] = parents.as_slice() else {
                        return None;
                    };
                    Some(parent.path.clone())
                });
            self.cross
                .parents
                .borrow_mut()
                .insert(template_path.to_owned(), resolved.clone());
            resolved
        }
    }

    /// The type of the `index`-th parameter of a macro: what its call sites
    /// pass, and its default where a call passes nothing.
    pub(crate) fn macro_parameter_type(
        &self,
        template_path: &str,
        root: &SyntaxNode,
        macro_node: &SyntaxNode,
        index: usize,
    ) -> Type {
        if let Some(invocation) = &self.invocation
            && invocation.declaration == *macro_node
        {
            return invocation
                .arguments
                .get(index)
                .cloned()
                .unwrap_or_else(Type::unknown);
        }
        let Some(_hop) = hop() else {
            return Type::unknown();
        };
        let Some(macro_name) = direct_child(macro_node, TWIG_MACRO_STARTING_BLOCK)
            .and_then(|start| start.child_token_of_kind(TK_WORD))
            .map(|token| token.text().to_owned())
        else {
            return Type::unknown();
        };
        let parameters = macro_parameter_names(macro_node);
        let Some(parameter) = parameters.get(index) else {
            return Type::unknown();
        };
        let own_names = self.template_names(template_path);
        let own_path = clean(template_path);
        // The calls in this document, as it is now.
        let mut calls: Vec<(String, SyntaxNode, SyntaxNode)> = self
            .macro_references(template_path, root)
            .iter()
            .filter(|reference| {
                reference.role == MacroReferenceRole::Usage
                    && reference.name == macro_name
                    && reference
                        .templates
                        .iter()
                        .any(|template| own_names.contains(template))
            })
            .filter_map(|reference| node_at(root, reference.range, &[TWIG_FUNCTION_CALL]))
            .map(|call| (template_path.to_owned(), root.clone(), call))
            .collect();
        // The calls in other templates, as indexed.
        if let Some(twig) = self.twig {
            for template in &own_names {
                for usage in twig
                    .get_macro_usages(template, &macro_name)
                    .unwrap_or_default()
                {
                    if clean(&usage.file_path) == own_path {
                        continue;
                    }
                    let Some(other_root) = self.caller_root(twig, &usage.file_path) else {
                        return Type::unknown();
                    };
                    // An import names the macro without calling it.
                    if let Some(call) = node_at(&other_root, usage.range, &[TWIG_FUNCTION_CALL]) {
                        calls.push((usage.file_path, other_root, call));
                    }
                }
            }
        }
        calls.dedup_by(|left, right| left.0 == right.0 && left.2 == right.2);
        if calls.is_empty() || calls.len() > MAX_SITES {
            return Type::unknown();
        }
        let default = macro_parameter_default(macro_node, index);
        let mut values = Vec::new();
        for (path, call_root, call) in calls {
            // The reference names the macro; the call around it has the
            // arguments.
            if function_name_operand(&call).is_none() {
                continue;
            }
            let other = self.in_template(&path, &call_root);
            let value = match call_argument(&call, index, parameter) {
                Some(argument) => other.expression_type(&path, &call_root, Some(&argument)),
                None => match &default {
                    Some(default) => self.expression_type(template_path, root, Some(default)),
                    None => Type::null(),
                },
            };
            values.push(value);
        }
        all_known(values)
    }
}

/// Whether an app script renders the view through its response service. PHP
/// render calls supply their variables through the PHP index instead.
pub(crate) fn is_script_render(
    twig: &crate::TwigIndexer,
    reference: &crate::TemplateReference,
) -> bool {
    reference.kind == TemplateReferenceKind::Render && twig.is_app_script(&reference.file_path)
}

/// Whether the second argument of an `include()` call is named, so no
/// positional variables hash exists.
fn has_named_second(call: &SyntaxNode) -> bool {
    direct_child(call, TWIG_ARGUMENTS)
        .and_then(|arguments| twigquery::list_items(&arguments).nth(1))
        .is_some_and(|argument| argument.kind() == TWIG_NAMED_ARGUMENT)
}

/// The value expression of `key` in a literal hash.
fn hash_value(hash: &SyntaxNode, key: &str) -> Option<SyntaxNode> {
    let items = direct_child(hash, TWIG_LITERAL_HASH_ITEMS)?;
    direct_twig_children(&items, TWIG_LITERAL_HASH_PAIR)
        .into_iter()
        .find(|pair| {
            direct_child(pair, TWIG_LITERAL_HASH_KEY).is_some_and(|name| {
                let text = name.text_string();
                text.trim().trim_matches(['\'', '"']) == key
            })
        })
        .and_then(|pair| direct_child(&pair, TWIG_EXPRESSION))
}

/// The default value of the `index`-th parameter of a macro.
pub(crate) fn macro_parameter_default(macro_node: &SyntaxNode, index: usize) -> Option<SyntaxNode> {
    let arguments = direct_child(macro_node, TWIG_MACRO_STARTING_BLOCK)
        .and_then(|start| direct_child(&start, TWIG_ARGUMENTS))?;
    let parameter = arguments
        .children()
        .filter(|argument| matches!(argument.kind(), TWIG_NAMED_ARGUMENT | TWIG_EXPRESSION))
        .nth(index)?;
    (parameter.kind() == TWIG_NAMED_ARGUMENT)
        .then(|| direct_child(&parameter, TWIG_EXPRESSION))
        .flatten()
}
