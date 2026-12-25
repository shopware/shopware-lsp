//! Explain a resolved Twig value using the same scoped bindings and caller
//! sites as type inference. Only an explicit request constructs a trace.

use crate::context::{MAX_SITES, Provided, hop};
use crate::inference::{ScopedBinding, SetBinding, arrow_parameter_names, scoped_hash_binding};
use crate::macros::{direct_child, literal_name};
use crate::{LoopBinding, PhpAccessResolver, TemplateReferenceKind};
use swlsp_parser_twig::syntax::*;
use swlsp_php_semantic::{SymbolId, SymbolKind};
use swlsp_php_types::Type;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt as _, TextRange};

/// An origin points at a concrete source location. Keep the actual Twig
/// snapshot for links into unsaved templates, including the caller.
pub struct VariableOrigin {
    pub kind: OriginKind,
    pub expression: String,
    pub ty: Type,
    pub path: String,
    pub range: TextRange,
    pub root: Option<SyntaxNode>,
}

pub enum OriginKind {
    Member {
        id: SymbolId,
        label: String,
    },
    Slot {
        live_source: Option<std::sync::Arc<str>>,
    },
    Loop,
    LoopKey,
    Assignment,
    With,
    Annotation,
    Types,
    Caller(TemplateReferenceKind),
    Render(String),
    Global,
}

#[derive(Default)]
pub struct OriginTrace {
    pub steps: Vec<VariableOrigin>,
    /// Direct alternatives at the end of the chain, if there is more than one.
    pub alternatives_from: Option<usize>,
    pub truncated: bool,
}

struct Trace<'a> {
    result: OriginTrace,
    cancelled: &'a dyn Fn() -> bool,
    visited: Vec<(String, String)>,
}

impl Trace<'_> {
    fn stop(&mut self) -> bool {
        if self.result.steps.len() >= 16 {
            self.result.truncated = true;
        }
        self.result.truncated || (self.cancelled)()
    }

    fn push(&mut self, step: VariableOrigin) {
        if !self.stop()
            && !self
                .result
                .steps
                .iter()
                .any(|s| s.path == step.path && s.range == step.range)
        {
            self.result.steps.push(step);
        }
    }
}

#[derive(Clone, Copy)]
struct Site<'a> {
    path: &'a str,
    root: &'a SyntaxNode,
    resolver: &'a PhpAccessResolver<'a>,
}

impl PhpAccessResolver<'_> {
    /// Follow the selected name or accessor back towards its inputs. Branches
    /// list the alternative bindings instead of picking one arbitrarily.
    pub fn variable_origins(
        &self,
        path: &str,
        root: &SyntaxNode,
        node: &SyntaxNode,
        cancelled: &dyn Fn() -> bool,
    ) -> OriginTrace {
        let mut trace = Trace {
            result: OriginTrace::default(),
            cancelled,
            visited: Vec::new(),
        };
        let resolver = self.clone().for_document(root);
        let site = Site {
            path,
            root,
            resolver: &resolver,
        };
        if node.kind() == TWIG_LITERAL_NAME
            && let Some(accessor) = node.ancestors().find(|a| {
                a.kind() == TWIG_ACCESSOR
                    && crate::accessor_member_name_node(a).as_ref() == Some(node)
            })
        {
            site.expression(&mut trace, &accessor);
        } else {
            site.expression(&mut trace, node);
        }
        trace.result
    }
}

impl Site<'_> {
    fn step(
        self,
        kind: OriginKind,
        expression: String,
        ty: Type,
        range: TextRange,
    ) -> VariableOrigin {
        VariableOrigin {
            kind,
            expression,
            ty,
            path: self.path.to_owned(),
            range,
            root: Some(self.root.clone()),
        }
    }

    fn expression(self, trace: &mut Trace, value: &SyntaxNode) {
        // Follow the receiver only. A filter argument, index or function
        // argument is not the source of the receiver.
        let mut node = crate::narrowing::unwrap(value);
        // A long chain may contain no resolved members at all.
        for _ in 0..crate::inference::MAX_DEPTH {
            if trace.stop() {
                return;
            }
            match node.kind() {
                TWIG_LITERAL_NAME => {
                    self.name(trace, &node, &literal_name(&node).0);
                    return;
                }
                TWIG_ACCESSOR => {
                    if let Some(resolution) =
                        self.resolver.resolve_accessor(self.path, self.root, &node)
                    {
                        for member in resolution.members {
                            if trace.stop() {
                                return;
                            }
                            let symbol = member.symbol;
                            let mut label = symbol.fully_qualified.to_string();
                            if symbol.kind == SymbolKind::Method {
                                label.push_str("()");
                            }
                            trace.push(VariableOrigin {
                                kind: OriginKind::Member {
                                    id: symbol.id,
                                    label,
                                },
                                expression: snippet(&node),
                                ty: member.ty,
                                path: symbol.path.to_string(),
                                range: if symbol.selection_range.is_empty() {
                                    symbol.range
                                } else {
                                    symbol.selection_range
                                },
                                root: None,
                            });
                        }
                    }
                }
                TWIG_FUNCTION_CALL => {
                    if let Some(arg) = self.resolver.slot_call(self.path, self.root, &node)
                        && let Some(slot) = arg.slot()
                    {
                        trace.push(VariableOrigin {
                            kind: OriginKind::Slot {
                                live_source: arg.block.live_source.clone(),
                            },
                            expression: format!("{} → {}", arg.name, slot.element),
                            ty: Type::unknown(),
                            path: arg.block.path.clone(),
                            range: slot.range,
                            root: None,
                        });
                    }
                }
                TWIG_FILTER | TWIG_INDEX_LOOKUP => {}
                _ => return,
            }
            let Some(operand) = direct_child(&node, TWIG_OPERAND) else {
                return;
            };
            let inner = crate::narrowing::unwrap(&operand);
            if node.kind() == TWIG_FUNCTION_CALL && inner.kind() != TWIG_ACCESSOR {
                return;
            }
            node = inner;
        }
        trace.result.truncated = true;
    }

    fn name(self, trace: &mut Trace, anchor: &SyntaxNode, name: &str) {
        let binding = if anchor.kind() == TWIG_LITERAL_NAME {
            LoopBinding::at(anchor)
        } else {
            LoopBinding::enclosing(anchor, name)
        };
        if let Some(binding) = binding {
            let kind = if binding.is_key {
                OriginKind::LoopKey
            } else {
                OriginKind::Loop
            };
            trace.push(self.step(
                kind,
                format!("{name} in {}", snippet(&binding.collection)),
                binding.ty(self.resolver, self.path, self.root),
                binding.declaration,
            ));
            self.expression(trace, &binding.collection);
            return;
        }
        if let Some(sets) = self.resolver.prepared_sets(self.root)
            && let Some(bindings) = sets.get(name)
        {
            if let Some(target) = bindings.iter().find(|b| b.target == *anchor) {
                self.assignment(trace, name, target, true);
                return;
            }
            let (visible, complete) = crate::locals::visible_sets(bindings, anchor, name);
            for binding in &visible {
                if trace.stop() {
                    return;
                }
                self.assignment(trace, name, binding, complete && visible.len() == 1);
            }
            if complete {
                return;
            }
        }
        for scope in anchor.ancestors().skip(1) {
            if scope.kind() == TWIG_ARROW_FUNCTION
                && arrow_parameter_names(&scope).iter().any(|p| p == name)
            {
                return;
            }
            if let Some(scoped) = scoped_hash_binding(&scope, anchor, name) {
                if let ScopedBinding::Expression(expr) = scoped {
                    trace.push(
                        self.step(
                            OriginKind::With,
                            format!("{name}: {}", snippet(&expr)),
                            self.resolver
                                .expression_type(self.path, self.root, Some(&expr)),
                            expr.range_trimmed_trivia(),
                        ),
                    );
                    self.expression(trace, &expr);
                } else {
                    self.global(trace, name);
                }
                return;
            }
        }
        if let Some(ty) = self
            .resolver
            .script_variable_type(self.path, self.root, anchor, name)
        {
            if let Some(symbol) = self.resolver.script_class(&ty) {
                trace.push(VariableOrigin {
                    kind: OriginKind::Member {
                        id: symbol.id,
                        label: symbol.fully_qualified.to_string(),
                    },
                    expression: name.to_owned(),
                    ty,
                    path: symbol.path.to_string(),
                    range: symbol.selection_range,
                    root: None,
                });
            }
            return;
        }
        if !anchor.ancestors().any(|s| s.kind() == TWIG_MACRO) {
            self.input(trace, name);
        }
    }

    fn assignment(self, trace: &mut Trace, name: &str, binding: &SetBinding, follow: bool) {
        let expr = binding
            .value
            .as_ref()
            .map_or_else(|| name.to_owned(), |v| format!("{name} = {}", snippet(v)));
        trace.push(
            self.step(
                OriginKind::Assignment,
                expr,
                self.resolver
                    .binding_type(self.path, self.root, name, binding),
                binding.target.range_trimmed_trivia(),
            ),
        );
        if follow && let Some(value) = &binding.value {
            self.expression(trace, value);
        }
    }

    fn input(self, trace: &mut Trace, name: &str) {
        if trace.stop()
            || trace
                .visited
                .iter()
                .any(|(path, n)| crate::path::same_path(path, self.path) && n == name)
        {
            return;
        }
        trace.visited.push((self.path.to_owned(), name.to_owned()));
        // An annotation supplies a type but does not supply a runtime value.
        let declarations = self.resolver.declarations_for(self.root);
        let declaration = declarations.get(name);
        if let Some(decl) = declaration {
            let kind = if decl.from_types_tag {
                OriginKind::Types
            } else {
                OriginKind::Annotation
            };
            trace.push(self.step(kind, name.to_owned(), decl.ty.clone(), decl.name_range));
        }
        let sources_start = trace.result.steps.len();
        if let Some(php) = self.resolver.php
            && let Ok(sources) =
                php.twig_template_variable_sources(name, &self.resolver.template_names(self.path))
        {
            for source in sources {
                if trace.stop() {
                    return;
                }
                if source.range.end < source.range.start {
                    continue;
                }
                trace.push(VariableOrigin {
                    kind: OriginKind::Render(source.template),
                    expression: name.to_owned(),
                    ty: swlsp_php_types::parse(&source.ty).unwrap_or_else(|_| Type::unknown()),
                    path: source.file,
                    range: TextRange::new(source.range.start.into(), source.range.end.into()),
                    root: None,
                });
            }
        }
        if sources_start == trace.result.steps.len()
            && declaration.is_none()
            && self.global(trace, name)
        {
            return;
        }
        if trace.stop() {
            return;
        }
        if let Some(parent) = self.resolver.parent_assignment(self.path, self.root, name) {
            let Some(_hop) = hop() else { return };
            let resolver = self.resolver.in_template(&parent.path, &parent.root);
            let site = Site {
                path: &parent.path,
                root: &parent.root,
                resolver: &resolver,
            };
            site.assignment(trace, name, &parent.binding, true);
        } else {
            let Some(_hop) = hop() else { return };
            self.callers(trace, name, sources_start);
        }
    }

    fn global(self, trace: &mut Trace, name: &str) -> bool {
        let Some(twig) = self.resolver.twig else {
            return false;
        };
        let ty = self.resolver.global_type(name);
        if ty.is_unknown() {
            return false;
        }
        let Ok(globals) = twig.get_globals(name) else {
            return false;
        };
        for global in &globals {
            if trace.stop() {
                break;
            }
            trace.push(VariableOrigin {
                kind: OriginKind::Global,
                expression: name.to_owned(),
                ty: ty.clone(),
                path: global.file.clone(),
                range: global.range,
                root: None,
            });
        }
        !globals.is_empty()
    }

    fn callers(self, trace: &mut Trace, name: &str, sources_start: usize) {
        let Some(twig) = self.resolver.twig else {
            return;
        };
        let sites = self.resolver.caller_sites(twig, self.path);
        if sites.len() > MAX_SITES {
            return;
        }
        // Expand one unambiguous chain. With multiple sources, link to
        // each site and let the next hover continue in that document.
        let follow = sites.len() == 1 && trace.result.steps.len() == sources_start;
        for site in sites.iter() {
            if trace.stop() {
                return;
            }
            let path = &site.file_path;
            if trace
                .visited
                .iter()
                .any(|(p, n)| crate::path::same_path(p, path) && n == name)
            {
                continue;
            }
            let Some(root) = self.resolver.caller_root(twig, path) else {
                continue;
            };
            let Some(tag) = PhpAccessResolver::caller_tag(&root, site) else {
                continue;
            };
            let resolver = self.resolver.in_template(path, &root);
            let Some(value) = resolver.provided_value(&root, &tag, name) else {
                continue;
            };
            let caller = Site {
                path,
                root: &root,
                resolver: &resolver,
            };
            if matches!(value, Provided::Child)
                && let Some(binding) = resolver.top_level_binding(&root, name)
            {
                caller.assignment(trace, name, &binding, follow);
                continue;
            }
            let (expression, range) = match &value {
                Provided::Expression(expr) => (
                    format!("{name}: {}", snippet(expr)),
                    expr.range_trimmed_trivia(),
                ),
                Provided::Shorthand(key) => (name.to_owned(), key.range_trimmed_trivia()),
                _ => (name.to_owned(), site.range),
            };
            let ty = resolver.provided_type(path, &root, &tag, name, &value);
            if ty.is_unknown() && !matches!(value, Provided::Expression(_)) {
                continue;
            }
            trace.push(caller.step(OriginKind::Caller(site.kind), expression, ty, range));
            if follow {
                match value {
                    Provided::Expression(expr) => caller.expression(trace, &expr),
                    Provided::Shorthand(key) => caller.name(trace, &key, name),
                    Provided::Context => caller.name(trace, &tag, name),
                    Provided::Child => caller.input(trace, name),
                }
            }
        }
        if !follow && trace.result.steps.len() > sources_start + 1 {
            trace.result.alternatives_from = Some(sources_start);
        }
    }
}

fn snippet(node: &SyntaxNode) -> String {
    let text = node.text_string();
    let mut chars = text.trim().chars();
    let mut value: String = chars.by_ref().take(100).collect();
    if chars.next().is_some() {
        value.push('…');
    }
    value
}
