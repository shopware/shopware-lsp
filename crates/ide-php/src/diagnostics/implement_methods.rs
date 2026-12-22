//! Generate one set of implementations from the current abstract-method issues.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use swlsp_lsp::{
    BoxError, Cancelled, Context, FixContext, FixId, FixPresentation, FixResolution, QuickFix,
    RewriteQuickFix,
};
use swlsp_lsp_phpsemantic::IMPLEMENT_METHODS_FIX_ID;
use swlsp_lsp_protocol::CodeActionKind;
use swlsp_parser_php::query;
use swlsp_parser_php::syntax::{PHP_NAMESPACE, PHP_PARAMETER, TK_NUMBER, TK_STRING};
use swlsp_php_resolver::MemberResolver;
use swlsp_php_rewrite::Editor;
use swlsp_php_semantic::{Flags, Parameter, Str, Symbol, SymbolKind, SymbolView, Visibility};
use swlsp_php_types::{Kind, Relations, Type};
use swlsp_rewrite::{DocumentPlan, WorkspacePlan};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextSize};

use super::PhpFeatures;
use crate::inspections::resolve_anchor;

#[cfg(test)]
pub(super) const ID: &str = IMPLEMENT_METHODS_FIX_ID;

pub(super) struct ImplementMethods(pub Arc<PhpFeatures>);

impl QuickFix for ImplementMethods {
    fn id(&self) -> FixId {
        IMPLEMENT_METHODS_FIX_ID.into()
    }

    fn present(
        &self,
        ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        Ok(self
            .has_implementable_method(ctx, fix)?
            .then(|| FixPresentation {
                title: "Implement missing methods".into(),
                kind: Some(CodeActionKind::QUICKFIX),
                preferred: false,
                resolution: FixResolution::Lazy,
            }))
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for ImplementMethods {
    fn supports_fix_all(&self) -> bool {
        false
    }

    fn build(&self, ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        let Some(collected) = self.collect_methods(ctx, fix)? else {
            return Err(swlsp_rewrite::HandleError::Stale.into());
        };
        let doc = &fix.document;
        let root = doc.root();
        let editor_root = root
            .as_ref()
            .filter(|root| query::nodes(root, &[PHP_NAMESPACE]).len() <= 1);
        let mut editor = Editor::new(doc.source(), editor_root);
        let mut rendered = Vec::with_capacity(collected.methods.len());
        for method in collected.methods.values() {
            rendered.push(render_method(method, &mut editor)?);
        }
        editor.insert_class_member(&collected.class, &rendered.join("\n\n"))?;
        let mut edits = editor.finish()?;
        if has_crlf(doc.source()) {
            for edit in &mut edits {
                edit.new_text = edit.new_text.replace("\r\n", "\n").replace('\n', "\r\n");
            }
        }
        Ok(WorkspacePlan {
            documents: vec![
                DocumentPlan::new(
                    doc.uri.clone(),
                    Some(doc.version),
                    doc.source_arc().clone(),
                    edits,
                )
                .with_line_index(doc.line_index_arc().clone()),
            ],
            ..WorkspacePlan::default()
        })
    }
}

struct CollectedMethods {
    class: SyntaxNode,
    methods: BTreeMap<String, MethodContract>,
}

struct TargetClass<'a> {
    class: SyntaxNode,
    start: TextSize,
    hierarchy: Vec<SymbolView<'a>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ParamDefault {
    None,
    Literal(String),
    /// Parameter default lives in an unopened file; deferred until `build()`
    /// so `present()` never reads or parses files from disk.
    PendingExternal,
}

#[derive(Clone, Debug, PartialEq)]
struct ParamContract {
    name: Str,
    native_type: Type,
    by_reference: bool,
    variadic: bool,
    optional: bool,
    default: ParamDefault,
}

#[derive(Clone, Debug, PartialEq)]
struct MethodContract {
    name: Str,
    owner_fqn: Str,
    visibility: Visibility,
    is_static: bool,
    by_reference: bool,
    parameters: Vec<ParamContract>,
    return_type: Type,
}

struct ContractCollector<'a> {
    ctx: &'a Context,
    fix: &'a FixContext,
    state: &'a swlsp_lsp_phpanalysis::State,
    resolver: MemberResolver<'a>,
    relations: Relations<'a>,
    sources: HashMap<String, Option<SyntaxNode>>,
    allow_disk_read: bool,
}

impl<'a> ContractCollector<'a> {
    fn new(
        ctx: &'a Context,
        fix: &'a FixContext,
        state: &'a swlsp_lsp_phpanalysis::State,
        allow_disk_read: bool,
    ) -> Self {
        Self {
            ctx,
            fix,
            state,
            resolver: MemberResolver::new(&state.snapshot),
            relations: state.snapshot.relations(),
            sources: HashMap::new(),
            allow_disk_read,
        }
    }

    fn resolve_target(&self, start: TextSize) -> Option<TargetClass<'a>> {
        let class = self
            .fix
            .document
            .root()
            .and_then(|root| root.token_at(start)?.parent())
            .and_then(|node| query::class_at(&node))?;
        let target = self
            .state
            .document
            .symbols
            .iter()
            .find(|symbol| symbol.is_class_like() && symbol.selection_range.start() == start)
            .and_then(|symbol| self.state.snapshot.symbol_view(&symbol.id))?;
        let hierarchy = self.resolver.hierarchy_views(target);
        Some(TargetClass {
            class,
            start,
            hierarchy,
        })
    }

    fn resolve_method(
        &mut self,
        hierarchy: &[SymbolView<'a>],
        required: SymbolView<'a>,
    ) -> Result<Option<MethodContract>, BoxError> {
        let contracts = self
            .resolver
            .method_declarations_in(hierarchy, required.name());
        if !contracts.iter().any(|c| c.id() == required.id()) {
            return Ok(None);
        }
        let mut parsed = Vec::with_capacity(contracts.len());
        for contract in contracts {
            self.ctx.check()?;
            let Some(owner) = self.state.snapshot.symbol_view(contract.container()) else {
                return Ok(None);
            };
            if owner.kind() != SymbolKind::Interface && !contract.flags().has(Flags::ABSTRACT) {
                return Ok(None);
            }
            if contract.visibility() == Visibility::Private {
                return Ok(None);
            }
            let method = contract.materialize_stored();
            let Some(entry) = self.extract_contract(&method, owner)? else {
                return Ok(None);
            };
            parsed.push(entry);
        }
        Ok(select_compatible(parsed, self.relations))
    }

    fn extract_contract(
        &mut self,
        method: &Symbol,
        owner: SymbolView<'_>,
    ) -> Result<Option<MethodContract>, BoxError> {
        let visibility = match method.visibility {
            Visibility::Private => return Ok(None),
            Visibility::Protected => Visibility::Protected,
            Visibility::Public => Visibility::Public,
        };
        let return_type = if method.native_type.is_unknown() {
            Type::unknown()
        } else {
            let Some(resolved) = resolve_native_type(&method.native_type, owner) else {
                return Ok(None);
            };
            resolved
        };
        let needs_default_source = method
            .parameters
            .iter()
            .any(|p| !p.flags.has(Flags::SYNTHETIC) && !p.default_range.is_empty());
        let default_root = if needs_default_source {
            self.resolve_default_source(&method.path)?
        } else {
            DefaultSource::Unavailable
        };

        let mut parameters = Vec::new();
        for p in method
            .parameters
            .iter()
            .filter(|p| !p.flags.has(Flags::SYNTHETIC))
        {
            let native_type = if p.native_type.is_unknown() {
                Type::unknown()
            } else {
                let Some(resolved) = resolve_native_type(&p.native_type, owner) else {
                    return Ok(None);
                };
                resolved
            };
            let variadic = p.flags.has(Flags::VARIADIC);
            let default = if !p.default_range.is_empty() {
                match &default_root {
                    DefaultSource::Root(root) => {
                        let Some(literal) = literal_default(root, p) else {
                            return Ok(None);
                        };
                        ParamDefault::Literal(literal)
                    }
                    DefaultSource::Deferred => ParamDefault::PendingExternal,
                    DefaultSource::Unavailable => return Ok(None),
                }
            } else if p.optional && !variadic {
                return Ok(None);
            } else {
                ParamDefault::None
            };
            parameters.push(ParamContract {
                name: Str::from(p.name.trim_start_matches('$')),
                native_type,
                by_reference: p.flags.has(Flags::BY_REFERENCE),
                variadic,
                optional: p.optional,
                default,
            });
        }

        Ok(Some(MethodContract {
            name: method.name.clone(),
            owner_fqn: Str::from(owner.fully_qualified()),
            visibility,
            is_static: method.flags.has(Flags::STATIC),
            by_reference: method.flags.has(Flags::BY_REFERENCE),
            parameters,
            return_type,
        }))
    }

    // Only defaults require source text. Resolve a declaring file at most once
    // per build, and skip disk I/O during `present()`.
    fn resolve_default_source(&mut self, path: &str) -> Result<DefaultSource, BoxError> {
        if path == self.state.document.path.as_str() {
            return Ok(self
                .fix
                .document
                .root()
                .map_or(DefaultSource::Unavailable, DefaultSource::Root));
        }
        if let Some(cached) = self.sources.get(path) {
            return Ok(cached
                .clone()
                .map_or(DefaultSource::Unavailable, DefaultSource::Root));
        }
        let uri = swlsp_uriutil::file_uri(path);
        if let Some(open) = self.fix.documents.open_document(&uri) {
            let root = open
                .parse_errors()
                .is_empty()
                .then(|| open.root())
                .flatten();
            self.sources.insert(path.to_owned(), root.clone());
            return Ok(root.map_or(DefaultSource::Unavailable, DefaultSource::Root));
        }
        if !self.allow_disk_read {
            return Ok(DefaultSource::Deferred);
        }
        self.ctx.check()?;
        let doc = match self.fix.documents.resolve_document(self.ctx, &uri) {
            Ok(snapshot) => snapshot.document,
            Err(error) if self.ctx.is_cancelled() || error.is::<Cancelled>() => {
                return Err(Box::new(Cancelled));
            }
            Err(_) => {
                self.sources.insert(path.to_owned(), None);
                return Ok(DefaultSource::Unavailable);
            }
        };
        let root = doc.parse_errors().is_empty().then(|| doc.root()).flatten();
        self.sources.insert(path.to_owned(), root.clone());
        Ok(root.map_or(DefaultSource::Unavailable, DefaultSource::Root))
    }
}

impl ImplementMethods {
    /// Checks whether at least one missing method on the anchored class can
    /// be generated, short-circuiting on the first match and never reading
    /// unopened files from disk.
    fn has_implementable_method(&self, ctx: &Context, fix: &FixContext) -> Result<bool, BoxError> {
        let anchor = resolve_anchor(fix)?;
        let doc = &fix.document;
        if !doc.parse_errors().is_empty() {
            return Ok(false);
        }
        let Some(index) = self.0.index() else {
            return Ok(false);
        };
        let Some(state) = swlsp_lsp_phpanalysis::for_document(index, doc)? else {
            return Ok(false);
        };
        let mut collector = ContractCollector::new(ctx, fix, &state, false);
        let Some(target) = collector.resolve_target(anchor.text_range().start()) else {
            return Ok(false);
        };
        let mut checked = HashSet::new();
        for issue in &state.document.issues {
            if issue.code != "php.abstract" || issue.range.start() != target.start {
                continue;
            }
            ctx.check()?;
            let Some(required) = issue
                .related
                .as_ref()
                .and_then(|id| state.snapshot.symbol_view(id))
            else {
                continue;
            };
            if !checked.insert(required.name().to_ascii_lowercase()) {
                continue;
            }
            if collector
                .resolve_method(&target.hierarchy, required)?
                .is_some()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Collects all safely implementable methods for the anchored class,
    /// skipping individual methods with conflicting contracts or uncopyable
    /// defaults.
    fn collect_methods(
        &self,
        ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<CollectedMethods>, BoxError> {
        let anchor = resolve_anchor(fix)?;
        let doc = &fix.document;
        if !doc.parse_errors().is_empty() {
            return Ok(None);
        }
        let Some(index) = self.0.index() else {
            return Ok(None);
        };
        let Some(state) = swlsp_lsp_phpanalysis::for_document(index, doc)? else {
            return Ok(None);
        };
        let mut collector = ContractCollector::new(ctx, fix, &state, true);
        let Some(target) = collector.resolve_target(anchor.text_range().start()) else {
            return Ok(None);
        };
        let mut methods = BTreeMap::new();
        let mut seen = HashSet::new();
        for issue in &state.document.issues {
            if issue.code != "php.abstract" || issue.range.start() != target.start {
                continue;
            }
            ctx.check()?;
            let Some(required) = issue
                .related
                .as_ref()
                .and_then(|id| state.snapshot.symbol_view(id))
            else {
                continue;
            };
            let key = required.name().to_ascii_lowercase();
            if !seen.insert(key.clone()) {
                continue;
            }
            if let Some(contract) = collector.resolve_method(&target.hierarchy, required)? {
                methods.insert(key, contract);
            }
        }
        if methods.is_empty() {
            return Ok(None);
        }
        Ok(Some(CollectedMethods {
            class: target.class,
            methods,
        }))
    }
}

enum DefaultSource {
    Root(SyntaxNode),
    Deferred,
    Unavailable,
}

/// Chooses one signature that satisfies every contract for the same method
/// name, supporting covariant return narrowing, contravariant parameter
/// widening, and visibility widening while rejecting real conflicts.
fn select_compatible(
    mut contracts: Vec<MethodContract>,
    relations: Relations<'_>,
) -> Option<MethodContract> {
    if contracts.is_empty() {
        return None;
    }
    if contracts.len() == 1 {
        return contracts.pop();
    }
    let visibility = contracts.iter().map(|c| c.visibility).min()?;
    let compatible: Vec<&MethodContract> = contracts
        .iter()
        .filter(|candidate| {
            contracts
                .iter()
                .all(|required| satisfies(candidate, visibility, required, relations))
        })
        .collect();
    let chosen = match compatible.as_slice() {
        [] => return None,
        [only] => (*only).clone(),
        many => {
            // Identical signatures (after widening visibility) agree unambiguously.
            if many.iter().all(|other| same_signature(many[0], other)) {
                many[0].clone()
            } else {
                // Prefer a single strictly more-derived declaring type (e.g. a
                // sub-interface refining an inherited contract).
                let derived: Vec<&MethodContract> = many
                    .iter()
                    .copied()
                    .filter(|candidate| {
                        let cand_ty = Type::named(&candidate.owner_fqn, Vec::new());
                        many.iter().all(|other| {
                            same_signature(candidate, other) || {
                                let other_ty = Type::named(&other.owner_fqn, Vec::new());
                                relations.is_subtype(&cand_ty, &other_ty)
                                    && !relations.is_subtype(&other_ty, &cand_ty)
                            }
                        })
                    })
                    .collect();
                if derived.is_empty()
                    || !derived
                        .iter()
                        .all(|other| same_signature(derived[0], other))
                {
                    return None;
                }
                derived[0].clone()
            }
        }
    };
    Some(MethodContract {
        visibility,
        ..chosen
    })
}

fn same_signature(left: &MethodContract, right: &MethodContract) -> bool {
    left.is_static == right.is_static
        && left.by_reference == right.by_reference
        && left.return_type == right.return_type
        && left.parameters == right.parameters
}

fn satisfies(
    candidate: &MethodContract,
    candidate_visibility: Visibility,
    required: &MethodContract,
    relations: Relations<'_>,
) -> bool {
    if candidate.is_static != required.is_static
        || candidate.by_reference != required.by_reference
        || candidate_visibility > required.visibility
        || candidate.parameters.len() < required.parameters.len()
    {
        return false;
    }
    for (cp, rp) in candidate.parameters.iter().zip(&required.parameters) {
        if cp.by_reference != rp.by_reference || cp.variadic != rp.variadic {
            return false;
        }
        if rp.optional && !rp.variadic && !cp.optional && !cp.variadic {
            return false;
        }
        let ct = if cp.native_type.is_unknown() {
            Type::MIXED
        } else {
            cp.native_type.clone()
        };
        let rt = if rp.native_type.is_unknown() {
            Type::MIXED
        } else {
            rp.native_type.clone()
        };
        if !relations.is_subtype(&rt, &ct) {
            return false;
        }
    }
    for extra in &candidate.parameters[required.parameters.len()..] {
        if !extra.optional && !extra.variadic {
            return false;
        }
    }
    if required.return_type.is_unknown() {
        return true;
    }
    if candidate.return_type.is_unknown() {
        return false;
    }
    relations.is_subtype(&candidate.return_type, &required.return_type)
}

/// Resolves relative native types (`self`, `parent`) against `owner` without
/// materializing `owner`, and rejects non-native types.
fn resolve_native_type(ty: &Type, owner: SymbolView<'_>) -> Option<Type> {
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

fn render_method(method: &MethodContract, editor: &mut Editor<'_>) -> Result<String, BoxError> {
    let mut out = match method.visibility {
        Visibility::Protected => String::from("protected "),
        Visibility::Public => String::from("public "),
        Visibility::Private => return Err(swlsp_rewrite::HandleError::Stale.into()),
    };
    if method.is_static {
        out.push_str("static ");
    }
    out.push_str("function ");
    if method.by_reference {
        out.push('&');
    }
    out.push_str(&method.name);
    out.push('(');
    for (i, p) in method.parameters.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        if !p.native_type.is_unknown() {
            out.push_str(&render_type(&p.native_type, editor)?);
            out.push(' ');
        }
        if p.by_reference {
            out.push('&');
        }
        if p.variadic {
            out.push_str("...");
        }
        out.push('$');
        out.push_str(&p.name);
        match &p.default {
            ParamDefault::None => {}
            ParamDefault::Literal(literal) => {
                out.push_str(" = ");
                out.push_str(literal);
            }
            ParamDefault::PendingExternal => {
                return Err(swlsp_rewrite::HandleError::Stale.into());
            }
        }
    }
    out.push(')');
    if !method.return_type.is_unknown() {
        out.push_str(": ");
        out.push_str(&render_type(&method.return_type, editor)?);
    }
    let exception = editor.class_reference("LogicException")?;
    out.push_str("\n{\n    throw new ");
    out.push_str(&exception);
    out.push_str("('Not implemented.');\n}");
    Ok(out)
}

fn render_type(ty: &Type, editor: &mut Editor<'_>) -> Result<String, BoxError> {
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

// Only copy defaults that retain their meaning in a different namespace.
fn literal_default(root: &SyntaxNode, parameter: &Parameter) -> Option<String> {
    let declaration = root
        .token_at(parameter.selection_range.start())?
        .parent()?
        .ancestors()
        .find(|n| n.kind() == PHP_PARAMETER)?;
    if query::parameter_name(&declaration) != parameter.name.as_str() {
        return None;
    }
    let node = query::parameter_default(&declaration)?;
    if node.range_trimmed_trivia() != parameter.default_range {
        return None;
    }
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

fn has_crlf(source: &str) -> bool {
    source
        .find('\n')
        .is_some_and(|index| index > 0 && source.as_bytes()[index - 1] == b'\r')
}
