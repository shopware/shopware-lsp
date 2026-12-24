//! General Twig semantic tokens: blocks, macros, imports, variables,
//! parameters, filters, functions, tests, PHP-backed member chains,
//! `{% types %}` declarations and Twig components.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use swlsp_lsp::{
    Context, ProviderResult, SemanticToken, SemanticTokensProvider, SemanticTokensRequest,
};
use swlsp_lsp_protocol::*;
use swlsp_parser_twig::ast::{
    AstNode, HtmlAttribute, HtmlEndingTag, HtmlStartingTag, TwigBinaryExpression, TwigFilter,
    TwigFunctionCall, TwigLiteralName,
};
use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax::*;
use swlsp_php::PhpIndex;
use swlsp_php_resolver::MemberResolver;
use swlsp_php_semantic::{Flags, Snapshot, SymbolKind, SymbolView, Visibility};
use swlsp_syntax::{Kind, SyntaxNode, SyntaxNodeExt, SyntaxToken, TextRange, TextSize};
use swlsp_textutil::{eq_ignore_case, lowercase};
use swlsp_twig::{
    PhpAccessResolver, TwigIndexer, twig_attribute_name, types_tag_class_references,
    types_tag_declarations,
};
use swlsp_twigcomponent as twigcomponent;

use crate::semantic::{has_suffix_fold, sort_tokens};

const TWIG_PREFIX: &str = "twig:";

/// Built-in Twig 3/4 functions (Core, Debug, StringLoader).
const TWIG_BUILTIN_FUNCTIONS: &[&str] = &[
    "attribute",
    "block",
    "constant",
    "cycle",
    "date",
    "dump",
    "enum",
    "enum_cases",
    "include",
    "max",
    "min",
    "parent",
    "random",
    "range",
    "source",
    "template_from_string",
];

/// Built-in Twig 3/4 filters (Core, Escaper).
const TWIG_BUILTIN_FILTERS: &[&str] = &[
    "abs",
    "batch",
    "capitalize",
    "column",
    "convert_encoding",
    "date",
    "date_modify",
    "default",
    "e",
    "escape",
    "filter",
    "find",
    "first",
    "format",
    "join",
    "json_encode",
    "keys",
    "last",
    "length",
    "lower",
    "map",
    "merge",
    "nl2br",
    "number_format",
    "raw",
    "reduce",
    "replace",
    "reverse",
    "round",
    "shuffle",
    "slice",
    "sort",
    "spaceless",
    "split",
    "striptags",
    "title",
    "trim",
    "u",
    "upper",
    "url_encode",
];

/// Built-in Twig 3/4 tests (excluding `null`/`true`/`false` literal keywords).
const TWIG_BUILTIN_TESTS: &[&str] = &[
    "constant",
    "defined",
    "divisible by",
    "empty",
    "even",
    "iterable",
    "mapping",
    "none",
    "odd",
    "same as",
    "sequence",
    "string",
];

const TWIG_LOOP_PROPERTIES: &[&str] = &[
    "first",
    "index",
    "index0",
    "last",
    "length",
    "parent",
    "revindex",
    "revindex0",
];

/// Semantic tokens for general Twig templates outside Administration Vue
/// markup.
pub struct TwigSymbolProvider {
    twig: Option<Arc<TwigIndexer>>,
    php: Option<PhpIndex>,
    components: Option<Arc<twigcomponent::Index>>,
}

impl TwigSymbolProvider {
    pub fn new(
        twig: Option<Arc<TwigIndexer>>,
        php: Option<PhpIndex>,
        components: Option<Arc<twigcomponent::Index>>,
    ) -> Self {
        Self {
            twig,
            php,
            components,
        }
    }
}

fn is_administration_template(uri: &str) -> bool {
    uri.replace('\\', "/")
        .contains("/Resources/app/administration/")
}

impl SemanticTokensProvider for TwigSymbolProvider {
    fn get_semantic_tokens(
        &self,
        ctx: &Context,
        request: &SemanticTokensRequest,
    ) -> ProviderResult<Vec<SemanticToken>> {
        let document = &request.document;
        if !has_suffix_fold(&document.uri, ".twig") || is_administration_template(&document.uri) {
            return Ok(Vec::new());
        }
        ctx.check()?;
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        let path = swlsp_uriutil::path(&document.uri).unwrap_or_default();
        let mut collector = Collector::new(
            ctx,
            self.twig.as_deref(),
            self.php.as_ref(),
            self.components.as_deref(),
            path,
            document.source(),
            &root,
        );
        collector.visit(&root)?;
        let mut result = collector.result;
        if !is_sorted_by_range(&result) {
            sort_tokens(&mut result);
        }
        Ok(result)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BindingKind {
    Variable,
    Parameter,
    MacroNamespace,
    ImportedMacro,
}

#[derive(Default)]
struct ScopeFrame {
    bindings: HashMap<String, BindingKind>,
    isolated: bool,
    in_loop: bool,
    in_macro: bool,
}

#[derive(Default)]
struct ComponentInfo {
    deprecated: bool,
    props: HashSet<String>,
}

#[derive(Clone, Copy)]
struct MemberSummary {
    token_type: u32,
    modifiers: u32,
}

struct Collector<'a> {
    ctx: &'a Context,
    twig: Option<&'a TwigIndexer>,
    php: Option<&'a PhpIndex>,
    components: Option<&'a twigcomponent::Index>,
    path: String,
    source: &'a str,
    root: &'a SyntaxNode,
    access: Option<PhpAccessResolver<'a>>,
    snapshot: Option<Arc<Snapshot>>,
    member_cache: HashMap<(String, String, bool), Option<MemberSummary>>,
    function_deprecated: HashMap<String, bool>,
    filter_deprecated: HashMap<String, bool>,
    test_deprecated: HashMap<String, bool>,
    component_info: HashMap<String, ComponentInfo>,
    scopes: Vec<ScopeFrame>,
    steps: usize,
    result: Vec<SemanticToken>,
}

impl<'a> Collector<'a> {
    fn new(
        ctx: &'a Context,
        twig: Option<&'a TwigIndexer>,
        php: Option<&'a PhpIndex>,
        components: Option<&'a twigcomponent::Index>,
        path: String,
        source: &'a str,
        root: &'a SyntaxNode,
    ) -> Self {
        Self {
            ctx,
            twig,
            php,
            components,
            path,
            source,
            root,
            access: None,
            snapshot: None,
            member_cache: HashMap::new(),
            function_deprecated: HashMap::new(),
            filter_deprecated: HashMap::new(),
            test_deprecated: HashMap::new(),
            component_info: HashMap::new(),
            scopes: vec![ScopeFrame::default()],
            steps: 0,
            result: Vec::new(),
        }
    }

    fn emit(&mut self, range: TextRange, token_type: u32, modifiers: u32) {
        if range.is_empty() {
            return;
        }
        self.result.push(SemanticToken {
            range,
            token_type,
            modifiers,
        });
    }

    fn tick(&mut self) -> ProviderResult<()> {
        let step = self.steps;
        self.steps += 1;
        if (step & 0xff) == 0 {
            self.ctx.check()?;
        }
        Ok(())
    }

    // -- scopes --------------------------------------------------------------

    fn lookup_binding(&self, name: &str) -> Option<BindingKind> {
        for frame in self.scopes.iter().rev() {
            if let Some(kind) = frame.bindings.get(name) {
                return Some(*kind);
            }
            if frame.isolated {
                break;
            }
        }
        None
    }

    fn bind(&mut self, name: String, kind: BindingKind) {
        if name.is_empty() {
            return;
        }
        if let Some(frame) = self.scopes.last_mut() {
            frame.bindings.insert(name, kind);
        }
    }

    fn in_loop(&self) -> bool {
        for frame in self.scopes.iter().rev() {
            if frame.in_loop {
                return true;
            }
            if frame.isolated {
                break;
            }
        }
        false
    }

    fn in_macro(&self) -> bool {
        for frame in self.scopes.iter().rev() {
            if frame.in_macro {
                return true;
            }
            if frame.isolated {
                break;
            }
        }
        false
    }

    // -- lazy index views ----------------------------------------------------

    fn snapshot(&mut self) -> Option<Arc<Snapshot>> {
        if let Some(snapshot) = &self.snapshot {
            return Some(snapshot.clone());
        }
        let snapshot = self.php?.semantic_snapshot();
        self.snapshot = Some(snapshot.clone());
        Some(snapshot)
    }

    fn prepare_access(&mut self) {
        if self.access.is_none() && (self.php.is_some() || self.twig.is_some()) {
            let resolver =
                PhpAccessResolver::for_suggestions(self.php, self.twig).for_document(self.root);
            if self.snapshot.is_none() {
                self.snapshot = Some(resolver.snapshot().clone());
            }
            self.access = Some(resolver);
        }
    }

    fn is_function_deprecated(&mut self, name: &str) -> bool {
        if let Some(&deprecated) = self.function_deprecated.get(name) {
            return deprecated;
        }
        let deprecated = self
            .twig
            .and_then(|twig| twig.twig_function_deprecation(name).ok())
            .flatten()
            .is_some();
        self.function_deprecated.insert(name.to_owned(), deprecated);
        deprecated
    }

    fn is_filter_deprecated(&mut self, name: &str) -> bool {
        if let Some(&deprecated) = self.filter_deprecated.get(name) {
            return deprecated;
        }
        let deprecated = self
            .twig
            .and_then(|twig| twig.twig_filter_deprecation(name).ok())
            .flatten()
            .is_some();
        self.filter_deprecated.insert(name.to_owned(), deprecated);
        deprecated
    }

    fn is_test_deprecated(&mut self, name: &str) -> bool {
        if let Some(&deprecated) = self.test_deprecated.get(name) {
            return deprecated;
        }
        let deprecated = self
            .twig
            .and_then(|twig| twig.twig_test_deprecation(name).ok())
            .flatten()
            .is_some();
        self.test_deprecated.insert(name.to_owned(), deprecated);
        deprecated
    }

    fn component_info(&mut self, raw_name: &str) -> (bool, bool, Option<HashSet<String>>) {
        let name = raw_name.trim().trim_matches(':');
        if name.is_empty() || self.components.is_none() {
            return (false, false, None);
        }
        if !self.component_info.contains_key(name) {
            let info = self.load_component_info(name);
            self.component_info.insert(name.to_owned(), info);
        }
        let info = &self.component_info[name];
        let props = (!info.props.is_empty()).then(|| info.props.clone());
        (true, info.deprecated, props)
    }

    fn load_component_info(&mut self, name: &str) -> ComponentInfo {
        let Some(index) = self.components else {
            return ComponentInfo::default();
        };
        let found = index.find(name).unwrap_or_default();
        let mut deprecated = false;
        if !found.is_empty()
            && found.iter().all(|component| !component.class.is_empty())
            && let Some(snapshot) = self.snapshot()
        {
            deprecated = found.iter().all(|component| {
                let class = component.class.trim().trim_matches('\\');
                let views = snapshot.class_views(class);
                !views.is_empty() && views.iter().all(|view| view.flags().has(Flags::DEPRECATED))
            });
        }
        let props = index
            .props(name)
            .unwrap_or_default()
            .into_iter()
            .map(|prop| lowercase(&prop.name))
            .collect();
        ComponentInfo { deprecated, props }
    }

    // -- traversal -----------------------------------------------------------

    fn visit(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        self.tick()?;
        match node.kind() {
            TWIG_COMMENT
            | HTML_COMMENT
            | TWIG_VERBATIM
            | HTML_TEXT
            | HTML_DOCTYPE
            | TWIG_LITERAL_NUMBER
            | TWIG_LITERAL_NULL
            | TWIG_LITERAL_BOOLEAN
            | TWIG_ENDIF_BLOCK
            | TWIG_ENDFOR_BLOCK
            | TWIG_ENDSET_BLOCK
            | TWIG_WITH_ENDING_BLOCK
            | TWIG_APPLY_ENDING_BLOCK
            | TWIG_AUTOESCAPE_ENDING_BLOCK
            | TWIG_SANDBOX_ENDING_BLOCK
            | TWIG_CACHE_ENDING_BLOCK
            | TWIG_EMBED_ENDING_BLOCK
            | TWIG_COMPONENT_ENDING_BLOCK
            | TWIG_TRANS_ENDING_BLOCK
            | TWIG_ASSETIC_ENDING_BLOCK
            | SHOPWARE_SILENT_FEATURE_CALL_ENDING_BLOCK
            | TWIG_FLUSH
            | TWIG_DEPRECATED
            | LUDTWIG_DIRECTIVE_FILE_IGNORE
            | LUDTWIG_DIRECTIVE_IGNORE
            | LUDTWIG_DIRECTIVE_RULE_LIST => Ok(()),

            TWIG_BLOCK => self.visit_block(node),
            TWIG_USE => self.visit_use(node),
            TWIG_MACRO => self.visit_macro(node),
            TWIG_IMPORT => self.visit_import(node),
            TWIG_FROM => self.visit_from(node),
            TWIG_SET => self.visit_set(node),
            TWIG_FOR => self.visit_for(node),
            TWIG_WITH => self.visit_with(node),
            TWIG_EMBED => self.visit_embed(node),
            TWIG_PROPS => self.visit_props(node),
            TWIG_TYPES => {
                self.visit_types(node);
                Ok(())
            }
            TWIG_APPLY_STARTING_BLOCK => self.visit_apply_starting_block(node),
            TWIG_ARROW_FUNCTION => self.visit_arrow_function(node),
            TWIG_BINARY_EXPRESSION => self.visit_binary_expression(node),
            TWIG_FILTER => self.visit_filter(node),
            TWIG_FUNCTION_CALL => self.visit_function_call(node),
            TWIG_NAMED_ARGUMENT => self.visit_named_argument(node),
            TWIG_ACCESSOR => self.visit_accessor(node, false),
            TWIG_LITERAL_HASH_ITEMS => self.visit_hash_items(node),
            TWIG_COMPONENT_STARTING_BLOCK => self.visit_component_starting_block(node),
            HTML_STARTING_TAG => self.visit_html_starting_tag(node),
            HTML_ENDING_TAG => {
                self.visit_html_ending_tag(node);
                Ok(())
            }
            TWIG_LITERAL_NAME => {
                if let Some((name, range)) = literal_name_parts(node) {
                    self.emit_variable_ref(&name, range);
                }
                Ok(())
            }
            _ => self.visit_children(node),
        }
    }

    fn visit_children(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        for child in node.children() {
            self.visit(&child)?;
        }
        Ok(())
    }

    // -- tags and declarations ----------------------------------------------

    fn visit_block(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        for child in node.children() {
            match child.kind() {
                TWIG_STARTING_BLOCK => {
                    if let Some(name) = child.child_token_of_kind(TK_WORD) {
                        self.emit(
                            name.text_range(),
                            SEMANTIC_TOKEN_METHOD,
                            SEMANTIC_MODIFIER_DECLARATION,
                        );
                    }
                    self.visit_children(&child)?;
                }
                BODY => {
                    self.scopes.push(ScopeFrame::default());
                    let result = self.visit_children(&child);
                    self.scopes.pop();
                    result?;
                }
                TWIG_ENDING_BLOCK => {
                    if let Some(name) = child.child_token_of_kind(TK_WORD) {
                        self.emit(name.text_range(), SEMANTIC_TOKEN_METHOD, 0);
                    }
                }
                _ => self.visit(&child)?,
            }
        }
        Ok(())
    }

    fn visit_use(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        for child in node.children() {
            if child.kind() != TWIG_OVERRIDE {
                continue;
            }
            let names: Vec<_> = child
                .children()
                .filter(|grand| grand.kind() == TWIG_LITERAL_NAME)
                .filter_map(|grand| literal_name_parts(&grand))
                .collect();
            match names.as_slice() {
                [(_, range)] => self.emit(*range, SEMANTIC_TOKEN_METHOD, 0),
                [(_, original), (_, alias), ..] => {
                    self.emit(*original, SEMANTIC_TOKEN_METHOD, 0);
                    self.emit(*alias, SEMANTIC_TOKEN_METHOD, SEMANTIC_MODIFIER_DECLARATION);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn visit_macro(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        let mut params = Vec::new();
        for child in node.children() {
            match child.kind() {
                TWIG_MACRO_STARTING_BLOCK => {
                    if let Some(name) = token_after(&child, TK_MACRO, TK_WORD) {
                        self.emit(
                            name.text_range(),
                            SEMANTIC_TOKEN_FUNCTION,
                            SEMANTIC_MODIFIER_DECLARATION,
                        );
                    }
                    if let Some(arguments) = direct_child(&child, TWIG_ARGUMENTS) {
                        self.visit_macro_parameters(&arguments, &mut params)?;
                    }
                }
                BODY => {
                    let mut frame = ScopeFrame {
                        isolated: true,
                        in_macro: true,
                        ..ScopeFrame::default()
                    };
                    for param in &params {
                        frame.bindings.insert(param.clone(), BindingKind::Parameter);
                    }
                    self.scopes.push(frame);
                    let result = self.visit_children(&child);
                    self.scopes.pop();
                    result?;
                }
                TWIG_MACRO_ENDING_BLOCK => {
                    if let Some(name) = token_after(&child, TK_ENDMACRO, TK_WORD) {
                        self.emit(name.text_range(), SEMANTIC_TOKEN_FUNCTION, 0);
                    }
                }
                _ => self.visit(&child)?,
            }
        }
        Ok(())
    }

    fn visit_macro_parameters(
        &mut self,
        arguments: &SyntaxNode,
        params: &mut Vec<String>,
    ) -> ProviderResult<()> {
        for arg in arguments.children() {
            match arg.kind() {
                TWIG_COMMENT => {}
                TWIG_NAMED_ARGUMENT => {
                    if let Some(name) = arg.child_token_of_kind(TK_WORD) {
                        params.push(name.text().to_owned());
                        self.emit(
                            name.text_range(),
                            SEMANTIC_TOKEN_PARAMETER,
                            SEMANTIC_MODIFIER_DECLARATION,
                        );
                    }
                    self.visit_children(&arg)?;
                }
                TWIG_EXPRESSION => {
                    if let Some(name_node) = unwrap_single_name(&arg)
                        && let Some((name, range)) = literal_name_parts(&name_node)
                    {
                        params.push(name);
                        self.emit(
                            range,
                            SEMANTIC_TOKEN_PARAMETER,
                            SEMANTIC_MODIFIER_DECLARATION,
                        );
                    } else {
                        self.visit(&arg)?;
                    }
                }
                _ => self.visit(&arg)?,
            }
        }
        Ok(())
    }

    fn visit_import(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        for child in node.children() {
            if child.kind() == TWIG_LITERAL_NAME {
                if let Some((name, range)) = literal_name_parts(&child) {
                    self.emit(
                        range,
                        SEMANTIC_TOKEN_NAMESPACE,
                        SEMANTIC_MODIFIER_DECLARATION,
                    );
                    self.bind(name, BindingKind::MacroNamespace);
                }
            } else {
                self.visit(&child)?;
            }
        }
        Ok(())
    }

    fn visit_from(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        for child in node.children() {
            if child.kind() != TWIG_OVERRIDE {
                self.visit(&child)?;
                continue;
            }
            let names: Vec<_> = child
                .children()
                .filter(|grand| grand.kind() == TWIG_LITERAL_NAME)
                .filter_map(|grand| literal_name_parts(&grand))
                .collect();
            match names.as_slice() {
                [(name, range)] => {
                    self.emit(
                        *range,
                        SEMANTIC_TOKEN_FUNCTION,
                        SEMANTIC_MODIFIER_DECLARATION,
                    );
                    self.bind(name.clone(), BindingKind::ImportedMacro);
                }
                [(_, original), (alias, alias_range), ..] => {
                    self.emit(*original, SEMANTIC_TOKEN_FUNCTION, 0);
                    self.emit(
                        *alias_range,
                        SEMANTIC_TOKEN_FUNCTION,
                        SEMANTIC_MODIFIER_DECLARATION,
                    );
                    self.bind(alias.clone(), BindingKind::ImportedMacro);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn visit_set(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        let mut assigned_names = Vec::new();
        for child in node.children() {
            match child.kind() {
                TWIG_SET_BLOCK => {
                    if let Some(assignment) = direct_child(&child, TWIG_ASSIGNMENT) {
                        for item in assignment.children() {
                            if item.kind() == TWIG_LITERAL_NAME {
                                if let Some((name, range)) = literal_name_parts(&item) {
                                    let (token_type, modifiers) = match self.lookup_binding(&name) {
                                        Some(BindingKind::Parameter) => (
                                            SEMANTIC_TOKEN_PARAMETER,
                                            SEMANTIC_MODIFIER_MODIFICATION,
                                        ),
                                        Some(_) => (
                                            SEMANTIC_TOKEN_VARIABLE,
                                            SEMANTIC_MODIFIER_MODIFICATION,
                                        ),
                                        None => {
                                            (SEMANTIC_TOKEN_VARIABLE, SEMANTIC_MODIFIER_DECLARATION)
                                        }
                                    };
                                    self.emit(range, token_type, modifiers);
                                    assigned_names.push(name);
                                }
                            } else {
                                self.visit(&item)?;
                            }
                        }
                    }
                }
                BODY => self.visit_children(&child)?,
                TWIG_ENDSET_BLOCK => {}
                _ => self.visit(&child)?,
            }
        }
        for name in assigned_names {
            let keep_parameter = self
                .scopes
                .last()
                .and_then(|frame| frame.bindings.get(&name))
                .is_some_and(|kind| *kind == BindingKind::Parameter);
            if !keep_parameter {
                self.bind(name, BindingKind::Variable);
            }
        }
        Ok(())
    }

    fn visit_for(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        let mut loop_vars = Vec::new();
        let mut seen_else = false;
        for child in node.children() {
            match child.kind() {
                TWIG_FOR_BLOCK => {
                    for item in child.children() {
                        if item.kind() == TWIG_LITERAL_NAME {
                            if let Some((name, range)) = literal_name_parts(&item) {
                                self.emit(
                                    range,
                                    SEMANTIC_TOKEN_VARIABLE,
                                    SEMANTIC_MODIFIER_DECLARATION,
                                );
                                loop_vars.push(name);
                            }
                        } else {
                            self.visit(&item)?;
                        }
                    }
                }
                TWIG_FOR_ELSE_BLOCK => seen_else = true,
                BODY if !seen_else => {
                    let mut frame = ScopeFrame {
                        in_loop: true,
                        ..ScopeFrame::default()
                    };
                    for var in &loop_vars {
                        frame.bindings.insert(var.clone(), BindingKind::Variable);
                    }
                    self.scopes.push(frame);
                    let result = self.visit_children(&child);
                    self.scopes.pop();
                    result?;
                }
                BODY => self.visit_children(&child)?,
                TWIG_ENDFOR_BLOCK => {}
                _ => self.visit(&child)?,
            }
        }
        Ok(())
    }

    fn visit_with(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        let mut isolated = false;
        let mut extra_vars = Vec::new();
        for child in node.children() {
            match child.kind() {
                TWIG_WITH_STARTING_BLOCK => {
                    isolated = child.child_token_of_kind(TK_ONLY).is_some();
                    extra_vars = collect_direct_hash_keys(&child);
                    self.visit_children(&child)?;
                }
                BODY => {
                    let mut frame = ScopeFrame {
                        isolated,
                        ..ScopeFrame::default()
                    };
                    for var in &extra_vars {
                        frame.bindings.insert(var.clone(), BindingKind::Variable);
                    }
                    self.scopes.push(frame);
                    let result = self.visit_children(&child);
                    self.scopes.pop();
                    result?;
                }
                TWIG_WITH_ENDING_BLOCK => {}
                _ => self.visit(&child)?,
            }
        }
        Ok(())
    }

    fn visit_embed(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        let mut isolated = false;
        let mut extra_vars = Vec::new();
        for child in node.children() {
            match child.kind() {
                TWIG_EMBED_STARTING_BLOCK => {
                    isolated = child.child_token_of_kind(TK_ONLY).is_some();
                    if let Some(with) = direct_child(&child, TWIG_INCLUDE_WITH) {
                        extra_vars = collect_direct_hash_keys(&with);
                    }
                    self.visit_children(&child)?;
                }
                BODY => {
                    let mut frame = ScopeFrame {
                        isolated,
                        ..ScopeFrame::default()
                    };
                    for var in &extra_vars {
                        frame.bindings.insert(var.clone(), BindingKind::Variable);
                    }
                    self.scopes.push(frame);
                    let result = self.visit_children(&child);
                    self.scopes.pop();
                    result?;
                }
                TWIG_EMBED_ENDING_BLOCK => {}
                _ => self.visit(&child)?,
            }
        }
        Ok(())
    }

    fn visit_props(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        for child in node.children() {
            if child.kind() != TWIG_PROP_DECLARATION {
                self.visit(&child)?;
                continue;
            }
            for item in child.children() {
                if item.kind() == TWIG_LITERAL_NAME {
                    if let Some((name, range)) = literal_name_parts(&item) {
                        self.emit(
                            range,
                            SEMANTIC_TOKEN_PROPERTY,
                            SEMANTIC_MODIFIER_DECLARATION,
                        );
                        self.bind(name, BindingKind::Variable);
                    }
                } else {
                    self.visit(&item)?;
                }
            }
        }
        Ok(())
    }

    fn visit_types(&mut self, node: &SyntaxNode) {
        let range = node.text_range();
        let start = u32::from(range.start()) as usize;
        let end = u32::from(range.end()) as usize;
        if end > self.source.len() || start >= end {
            return;
        }
        let slice = &self.source.as_bytes()[start..end];
        let base = range.start();
        let declarations = types_tag_declarations(slice);
        let class_refs = types_tag_class_references(slice);
        let mut refs_iter = class_refs.into_iter().peekable();
        for declaration in declarations {
            let name_range = offset_range(declaration.name_range, base);
            self.emit(
                name_range,
                SEMANTIC_TOKEN_VARIABLE,
                SEMANTIC_MODIFIER_DECLARATION,
            );
            self.bind(declaration.name, BindingKind::Variable);
            while let Some(class_ref) = refs_iter.peek() {
                if class_ref.range.start() > declaration.type_range.end() {
                    break;
                }
                let class_ref = refs_iter.next().expect("peeked class reference");
                if class_ref.range.start() < declaration.type_range.start() {
                    continue;
                }
                self.emit_php_type_reference(
                    &class_ref.name,
                    &class_ref.raw,
                    offset_range(class_ref.range, base),
                );
            }
        }
    }

    fn emit_php_type_reference(&mut self, fqn: &str, raw: &str, range: TextRange) {
        let (final_type, final_modifiers) = self.classify_php_class(fqn);
        let segments = qualified_name_segments(raw, range.start());
        let Some((last, namespaces)) = segments.split_last() else {
            return;
        };
        for &segment in namespaces {
            self.emit(segment, SEMANTIC_TOKEN_NAMESPACE, 0);
        }
        self.emit(*last, final_type, final_modifiers);
    }

    fn classify_php_class(&mut self, fqn: &str) -> (u32, u32) {
        let Some(snapshot) = self.snapshot() else {
            return (SEMANTIC_TOKEN_CLASS, 0);
        };
        let views = snapshot.class_views(fqn);
        let [view] = views.as_slice() else {
            return (SEMANTIC_TOKEN_CLASS, 0);
        };
        classify_php_type_view(&snapshot, *view)
    }

    // -- expressions, filters, functions, tests, accessors -------------------

    fn visit_apply_starting_block(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        for child in node.children() {
            self.visit_apply_target(&child)?;
        }
        Ok(())
    }

    fn visit_apply_target(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        match node.kind() {
            TWIG_FILTER => {
                if let Some(filter) = TwigFilter::cast(node.clone()) {
                    if let Some(operand) = filter.operand() {
                        for child in operand.syntax().children() {
                            self.visit_apply_target(&child)?;
                        }
                    }
                    if let Some(rhs) = filter.filter() {
                        self.visit_filter_rhs(rhs.syntax())?;
                    }
                }
                Ok(())
            }
            TWIG_LITERAL_NAME => {
                if let Some((name, range)) = literal_name_parts(node) {
                    self.emit_filter_name(&name, range);
                }
                Ok(())
            }
            _ => self.visit(node),
        }
    }

    fn visit_arrow_function(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        let mut params = Vec::new();
        for child in node.children() {
            if child.kind() == TWIG_ARGUMENTS {
                for name_node in twigquery::iterate_nodes(&child, &[TWIG_LITERAL_NAME]) {
                    if let Some((name, range)) = literal_name_parts(&name_node) {
                        self.emit(
                            range,
                            SEMANTIC_TOKEN_PARAMETER,
                            SEMANTIC_MODIFIER_DECLARATION,
                        );
                        params.push(name);
                    }
                }
            } else {
                let mut frame = ScopeFrame::default();
                for param in &params {
                    frame.bindings.insert(param.clone(), BindingKind::Parameter);
                }
                self.scopes.push(frame);
                let result = self.visit(&child);
                self.scopes.pop();
                result?;
            }
        }
        Ok(())
    }

    fn visit_binary_expression(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        let Some(binary) = TwigBinaryExpression::cast(node.clone()) else {
            return self.visit_children(node);
        };
        let is_test = binary
            .operator()
            .is_some_and(|op| matches!(op.kind(), TK_IS | TK_IS_NOT));
        if !is_test {
            return self.visit_children(node);
        }
        if let Some(lhs) = binary.lhs_expression() {
            self.visit(lhs.syntax())?;
        }
        if let Some(rhs) = binary.rhs_expression() {
            self.visit_test_rhs(rhs.syntax())?;
        }
        Ok(())
    }

    fn visit_test_rhs(&mut self, rhs: &SyntaxNode) -> ProviderResult<()> {
        let Some(inner) = unwrap_single_expression(rhs) else {
            return self.visit(rhs);
        };
        match inner.kind() {
            TWIG_LITERAL_NAME => {
                if let Some((name, range)) = literal_name_parts(&inner) {
                    self.emit_test_name(&name, range);
                }
                Ok(())
            }
            TWIG_FUNCTION_CALL => {
                if let Some(call) = TwigFunctionCall::cast(inner.clone())
                    && let Some(operand) = call.name_operand()
                    && let Some(name_node) = unwrap_single_name(operand.syntax())
                    && let Some((name, range)) = literal_name_parts(&name_node)
                {
                    self.emit_test_name(&name, range);
                    if let Some(arguments) = call.arguments() {
                        self.visit(arguments.syntax())?;
                    }
                    return Ok(());
                }
                self.visit(&inner)
            }
            TWIG_LITERAL_NULL | TWIG_LITERAL_BOOLEAN => Ok(()),
            _ => self.visit(&inner),
        }
    }

    fn visit_filter(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        let Some(filter) = TwigFilter::cast(node.clone()) else {
            return self.visit_children(node);
        };
        if let Some(operand) = filter.operand() {
            self.visit(operand.syntax())?;
        }
        if let Some(rhs) = filter.filter() {
            self.visit_filter_rhs(rhs.syntax())?;
        }
        Ok(())
    }

    fn visit_filter_rhs(&mut self, rhs: &SyntaxNode) -> ProviderResult<()> {
        for child in rhs.children() {
            if child.kind() == TWIG_LITERAL_NAME {
                if let Some((name, range)) = literal_name_parts(&child) {
                    self.emit_filter_name(&name, range);
                }
            } else {
                self.visit(&child)?;
            }
        }
        Ok(())
    }

    fn visit_function_call(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        let Some(call) = TwigFunctionCall::cast(node.clone()) else {
            return self.visit_children(node);
        };
        if let Some(operand) = call.name_operand() {
            match operand.syntax().children().next() {
                Some(child) if child.kind() == TWIG_ACCESSOR => {
                    self.visit_accessor(&child, true)?;
                }
                Some(child) if child.kind() == TWIG_LITERAL_NAME => {
                    if let Some((name, range)) = literal_name_parts(&child) {
                        self.emit_function_call_name(&name, range);
                    }
                }
                _ => self.visit(operand.syntax())?,
            }
        }
        if let Some(arguments) = call.arguments() {
            self.visit(arguments.syntax())?;
        }
        Ok(())
    }

    fn visit_named_argument(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        if let Some(name) = node.child_token_of_kind(TK_WORD) {
            self.emit(name.text_range(), SEMANTIC_TOKEN_PARAMETER, 0);
        }
        self.visit_children(node)
    }

    fn visit_accessor(&mut self, node: &SyntaxNode, is_call: bool) -> ProviderResult<()> {
        let mut operands = node.children().filter(|child| child.kind() == TWIG_OPERAND);
        let Some(lhs) = operands.next() else {
            return self.visit_children(node);
        };
        let rhs = operands.next();
        let rhs_name = rhs
            .as_ref()
            .and_then(|operand| direct_child(operand, TWIG_LITERAL_NAME))
            .and_then(|name_node| literal_name_parts(&name_node));

        // Handle direct macro namespace (`forms.input(...)`), `_self.macro()`,
        // and `loop.<prop>` without touching PHP resolution.
        if let Some(lhs_name_node) = direct_child(&lhs, TWIG_LITERAL_NAME)
            && let Some((lhs_name, lhs_range)) = literal_name_parts(&lhs_name_node)
        {
            if self.lookup_binding(&lhs_name) == Some(BindingKind::MacroNamespace) {
                self.emit(lhs_range, SEMANTIC_TOKEN_NAMESPACE, 0);
                if let Some((_, member_range)) = rhs_name {
                    self.emit(member_range, SEMANTIC_TOKEN_FUNCTION, 0);
                }
                return Ok(());
            }
            if is_call && lhs_name == "_self" {
                self.emit(
                    lhs_range,
                    SEMANTIC_TOKEN_VARIABLE,
                    SEMANTIC_MODIFIER_READONLY | SEMANTIC_MODIFIER_DEFAULT_LIBRARY,
                );
                if let Some((_, member_range)) = rhs_name {
                    self.emit(member_range, SEMANTIC_TOKEN_FUNCTION, 0);
                }
                return Ok(());
            }
            if lhs_name.eq_ignore_ascii_case("loop") && self.in_loop() {
                self.emit(
                    lhs_range,
                    SEMANTIC_TOKEN_VARIABLE,
                    SEMANTIC_MODIFIER_READONLY | SEMANTIC_MODIFIER_DEFAULT_LIBRARY,
                );
                if let Some((member_name, member_range)) = rhs_name {
                    let modifiers = if TWIG_LOOP_PROPERTIES.contains(&member_name.as_str()) {
                        SEMANTIC_MODIFIER_READONLY | SEMANTIC_MODIFIER_DEFAULT_LIBRARY
                    } else {
                        0
                    };
                    self.emit(member_range, SEMANTIC_TOKEN_PROPERTY, modifiers);
                }
                return Ok(());
            }
        }

        self.visit(&lhs)?;
        let Some((member_name, member_range)) = rhs_name else {
            return Ok(());
        };
        let summary = self.member_summary(node, &member_name, is_call);
        self.emit(member_range, summary.token_type, summary.modifiers);
        Ok(())
    }

    fn member_summary(
        &mut self,
        accessor: &SyntaxNode,
        member_name: &str,
        is_call: bool,
    ) -> MemberSummary {
        let mut summary = MemberSummary {
            token_type: if is_call {
                SEMANTIC_TOKEN_METHOD
            } else {
                SEMANTIC_TOKEN_PROPERTY
            },
            modifiers: 0,
        };
        self.prepare_access();
        let Some(access) = self.access.as_ref() else {
            return summary;
        };
        let receiver = access.accessor_receiver_type(&self.path, self.root, accessor);
        if receiver.is_unknown() {
            return summary;
        }

        // Only PHP metadata is structural. Two identical array shapes or
        // FieldConfig objects can have different registration origins.
        let config = !is_call && access.is_cms_config_member(&receiver, member_name);
        if receiver.kind() != swlsp_php_types::Kind::ArrayShape {
            let key = (receiver.key().into_owned(), member_name.to_owned(), is_call);
            let resolved = self.member_cache.entry(key).or_insert_with(|| {
                resolve_php_member_summary(access.snapshot(), &receiver, member_name, is_call)
            });
            if let Some(php) = *resolved {
                summary = php;
                summary.modifiers |= SEMANTIC_MODIFIER_PHP_MEMBER;
            }
        }
        if config {
            summary.modifiers |= SEMANTIC_MODIFIER_CMS_CONFIG;
        }
        summary
    }

    fn visit_hash_items(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        let key_type = if node
            .parent()
            .is_some_and(|hash| swlsp_twig::is_include_parameter_hash(&hash))
        {
            SEMANTIC_TOKEN_PARAMETER
        } else {
            SEMANTIC_TOKEN_PROPERTY
        };
        for child in node.children() {
            if child.kind() == TWIG_LITERAL_HASH_PAIR {
                self.tick()?;
                self.visit_hash_pair(&child, key_type)?;
            } else {
                self.visit(&child)?;
            }
        }
        Ok(())
    }

    fn visit_hash_pair(&mut self, node: &SyntaxNode, key_type: u32) -> ProviderResult<()> {
        let has_colon = node.child_token_of_kind(TK_COLON).is_some();
        for child in node.children() {
            if child.kind() == TWIG_LITERAL_HASH_KEY {
                if child.children().next().is_none() {
                    if let Some(word) = child.child_token_of_kind(TK_WORD) {
                        if has_colon {
                            self.emit(word.text_range(), key_type, 0);
                        } else {
                            self.emit_variable_ref(word.text(), word.text_range());
                        }
                    }
                } else {
                    self.visit_children(&child)?;
                }
            } else {
                self.visit(&child)?;
            }
        }
        Ok(())
    }

    // -- Twig components -----------------------------------------------------

    fn emit_component_name(&mut self, name: &str, range: TextRange, modifiers: u32) {
        let base = range.start();
        let bytes = name.as_bytes();
        let mut segments = Vec::new();
        let mut index = 0;
        while index < bytes.len() {
            while index < bytes.len() && bytes[index] == b':' {
                index += 1;
            }
            let start = index;
            while index < bytes.len() && bytes[index] != b':' {
                index += 1;
            }
            if index > start {
                segments.push(TextRange::new(
                    base + TextSize::from(start as u32),
                    base + TextSize::from(index as u32),
                ));
            }
        }
        if name.ends_with(':') {
            for segment in segments {
                self.emit(segment, SEMANTIC_TOKEN_NAMESPACE, 0);
            }
            return;
        }
        let Some((last, namespaces)) = segments.split_last() else {
            return;
        };
        for &segment in namespaces {
            self.emit(segment, SEMANTIC_TOKEN_NAMESPACE, 0);
        }
        self.emit(*last, SEMANTIC_TOKEN_CLASS, modifiers);
    }

    fn visit_component_starting_block(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        for child in node.children() {
            if child.kind() == TWIG_LITERAL_NAME {
                if let Some((name, range)) = literal_name_parts(&child) {
                    let (_, deprecated, _) = self.component_info(&name);
                    let modifiers = if deprecated {
                        SEMANTIC_MODIFIER_DEPRECATED
                    } else {
                        0
                    };
                    self.emit_component_name(&name, range, modifiers);
                }
            } else {
                self.visit(&child)?;
            }
        }
        Ok(())
    }

    fn visit_html_starting_tag(&mut self, node: &SyntaxNode) -> ProviderResult<()> {
        let Some(tag) = HtmlStartingTag::cast(node.clone()) else {
            return self.visit_children(node);
        };
        if !tag.is_twig_component() {
            return self.visit_children(node);
        }
        let Some(name_token) = tag.name() else {
            return self.visit_children(node);
        };
        let Some((component_name, name_range)) = twig_component_tag_parts(&name_token) else {
            return self.visit_children(node);
        };
        if eq_ignore_case(component_name, "block") {
            self.emit(name_range, SEMANTIC_TOKEN_KEYWORD, 0);
            return self.visit_children(node);
        }
        let (_, deprecated, props) = self.component_info(component_name);
        let modifiers = if deprecated {
            SEMANTIC_MODIFIER_DEPRECATED
        } else {
            0
        };
        self.emit_component_name(component_name, name_range, modifiers);
        for child in node.children() {
            if child.kind() == HTML_ATTRIBUTE_LIST {
                for item in child.children() {
                    if let Some(attribute) = HtmlAttribute::cast(item.clone()) {
                        self.visit_component_attribute(&attribute, props.as_ref())?;
                    } else {
                        self.visit(&item)?;
                    }
                }
            } else {
                self.visit(&child)?;
            }
        }
        Ok(())
    }

    fn visit_component_attribute(
        &mut self,
        attribute: &HtmlAttribute,
        known_props: Option<&HashSet<String>>,
    ) -> ProviderResult<()> {
        if let Some(name_token) = attribute.name() {
            let text = name_token.text();
            if let Some(prop) = text.strip_prefix(':') {
                if !prop.is_empty() {
                    let token_range = name_token.text_range();
                    self.emit(
                        TextRange::new(token_range.start() + TextSize::from(1), token_range.end()),
                        SEMANTIC_TOKEN_PROPERTY,
                        0,
                    );
                }
            } else if known_props.is_some_and(|props| props.contains(&lowercase(text))) {
                self.emit(name_token.text_range(), SEMANTIC_TOKEN_PROPERTY, 0);
            }
        }
        if let Some(value) = attribute.value() {
            self.visit(value.syntax())?;
        }
        Ok(())
    }

    fn visit_html_ending_tag(&mut self, node: &SyntaxNode) {
        let Some(tag) = HtmlEndingTag::cast(node.clone()) else {
            return;
        };
        if !tag.is_twig_component() {
            return;
        }
        let Some(name_token) = tag.name() else {
            return;
        };
        let Some((component_name, name_range)) = twig_component_tag_parts(&name_token) else {
            return;
        };
        if eq_ignore_case(component_name, "block") {
            self.emit(name_range, SEMANTIC_TOKEN_KEYWORD, 0);
            return;
        }
        let (_, deprecated, _) = self.component_info(component_name);
        let modifiers = if deprecated {
            SEMANTIC_MODIFIER_DEPRECATED
        } else {
            0
        };
        self.emit_component_name(component_name, name_range, modifiers);
    }

    // -- symbol classification -----------------------------------------------

    fn emit_variable_ref(&mut self, name: &str, range: TextRange) {
        if let Some(kind) = self.lookup_binding(name) {
            let token_type = match kind {
                BindingKind::Variable => SEMANTIC_TOKEN_VARIABLE,
                BindingKind::Parameter => SEMANTIC_TOKEN_PARAMETER,
                BindingKind::MacroNamespace => SEMANTIC_TOKEN_NAMESPACE,
                BindingKind::ImportedMacro => SEMANTIC_TOKEN_FUNCTION,
            };
            self.emit(range, token_type, 0);
            return;
        }
        if name == "varargs" && self.in_macro() {
            self.emit(
                range,
                SEMANTIC_TOKEN_PARAMETER,
                SEMANTIC_MODIFIER_READONLY | SEMANTIC_MODIFIER_DEFAULT_LIBRARY,
            );
            return;
        }
        if matches!(name, "hook" | "services" | "debug") && self.path.contains("scripts") {
            self.prepare_access();
            if let Some(access) = &self.access
                && let Some(node) = self.root.node_at(range.start())
                && access
                    .visible_script_variable(&self.path, self.root, &node, name)
                    .is_some()
            {
                if matches!(name, "services" | "debug") {
                    self.emit(
                        range,
                        SEMANTIC_TOKEN_VARIABLE,
                        SEMANTIC_MODIFIER_READONLY | SEMANTIC_MODIFIER_DEFAULT_LIBRARY,
                    );
                    return;
                }
                if !self.scopes.iter().any(|frame| frame.isolated) {
                    self.emit(range, SEMANTIC_TOKEN_PARAMETER, 0);
                    return;
                }
            }
        }
        if (name == "loop" && self.in_loop())
            || matches!(name, "_self" | "_context" | "_charset" | "app")
        {
            self.emit(
                range,
                SEMANTIC_TOKEN_VARIABLE,
                SEMANTIC_MODIFIER_READONLY | SEMANTIC_MODIFIER_DEFAULT_LIBRARY,
            );
            return;
        }
        let mut token = SEMANTIC_TOKEN_VARIABLE;
        if !self.scopes.iter().any(|frame| frame.isolated) {
            self.prepare_access();
            if self
                .access
                .as_ref()
                .is_some_and(|access| access.is_template_input(&self.path, self.root, name))
            {
                token = SEMANTIC_TOKEN_PARAMETER;
            }
        }
        self.emit(range, token, 0);
    }

    fn emit_function_call_name(&mut self, name: &str, range: TextRange) {
        if self.lookup_binding(name) == Some(BindingKind::ImportedMacro) {
            self.emit(range, SEMANTIC_TOKEN_FUNCTION, 0);
            return;
        }
        let mut modifiers = 0;
        if TWIG_BUILTIN_FUNCTIONS.contains(&name) {
            modifiers |= SEMANTIC_MODIFIER_DEFAULT_LIBRARY;
        }
        if self.is_function_deprecated(name) {
            modifiers |= SEMANTIC_MODIFIER_DEPRECATED;
        }
        self.emit(range, SEMANTIC_TOKEN_FUNCTION, modifiers);
    }

    fn emit_filter_name(&mut self, name: &str, range: TextRange) {
        let mut modifiers = 0;
        if TWIG_BUILTIN_FILTERS.contains(&name) {
            modifiers |= SEMANTIC_MODIFIER_DEFAULT_LIBRARY;
        }
        if self.is_filter_deprecated(name) {
            modifiers |= SEMANTIC_MODIFIER_DEPRECATED;
        }
        self.emit(range, SEMANTIC_TOKEN_FUNCTION, modifiers);
    }

    fn emit_test_name(&mut self, name: &str, range: TextRange) {
        let mut modifiers = 0;
        if TWIG_BUILTIN_TESTS.contains(&name) {
            modifiers |= SEMANTIC_MODIFIER_DEFAULT_LIBRARY;
        }
        if self.is_test_deprecated(name) {
            modifiers |= SEMANTIC_MODIFIER_DEPRECATED;
        }
        self.emit(range, SEMANTIC_TOKEN_FUNCTION, modifiers);
    }
}

// -- PHP member and type helpers ---------------------------------------------

#[derive(Default)]
struct MemberAccumulator {
    count: usize,
    token_type: u32,
    all_readonly: bool,
    all_static: bool,
    all_abstract: bool,
    all_deprecated: bool,
    all_default_library: bool,
}

impl MemberAccumulator {
    fn push(&mut self, view: SymbolView<'_>, token_type: u32) {
        let flags = view.flags();
        let kind = view.kind();
        let readonly = matches!(kind, SymbolKind::ClassConstant | SymbolKind::EnumCase)
            || flags.has(Flags::READONLY);
        let is_static = matches!(kind, SymbolKind::ClassConstant | SymbolKind::EnumCase)
            || flags.has(Flags::STATIC);
        let is_abstract = flags.has(Flags::ABSTRACT);
        let deprecated = flags.has(Flags::DEPRECATED);
        let default_library =
            flags.has(Flags::GENERATED_STUB) || view.path().starts_with("phpstub://");
        if self.count == 0 {
            self.token_type = token_type;
            self.all_readonly = readonly;
            self.all_static = is_static;
            self.all_abstract = is_abstract;
            self.all_deprecated = deprecated;
            self.all_default_library = default_library;
        } else {
            self.all_readonly &= readonly;
            self.all_static &= is_static;
            self.all_abstract &= is_abstract;
            self.all_deprecated &= deprecated;
            self.all_default_library &= default_library;
        }
        self.count += 1;
    }

    fn finish(self) -> Option<MemberSummary> {
        if self.count == 0 {
            return None;
        }
        let mut modifiers = 0;
        if self.all_readonly {
            modifiers |= SEMANTIC_MODIFIER_READONLY;
        }
        if self.all_static {
            modifiers |= SEMANTIC_MODIFIER_STATIC;
        }
        if self.all_abstract {
            modifiers |= SEMANTIC_MODIFIER_ABSTRACT;
        }
        if self.all_deprecated {
            modifiers |= SEMANTIC_MODIFIER_DEPRECATED;
        }
        if self.all_default_library {
            modifiers |= SEMANTIC_MODIFIER_DEFAULT_LIBRARY;
        }
        Some(MemberSummary {
            token_type: self.token_type,
            modifiers,
        })
    }
}

fn is_public_instance_member(view: SymbolView<'_>) -> bool {
    view.visibility() == Visibility::Public && !view.flags().has(Flags::STATIC)
}

fn resolve_php_member_summary(
    snapshot: &Snapshot,
    receiver: &swlsp_php_types::Type,
    name: &str,
    is_call: bool,
) -> Option<MemberSummary> {
    if name.is_empty() {
        return None;
    }
    let resolver = MemberResolver::new(snapshot);
    if is_call {
        let mut acc = MemberAccumulator::default();
        resolver.visit_method_ids(receiver, name, |view| {
            if is_public_instance_member(view) {
                acc.push(view, SEMANTIC_TOKEN_METHOD);
            }
            true
        });
        return acc.finish();
    }

    let mut properties = MemberAccumulator::default();
    // The PHP index folds names for lookup. Properties and constants
    // require exact spelling, unlike methods and virtual getter names.
    resolver.visit_property_ids(receiver, name, |view| {
        if is_public_instance_member(view) && view.name().trim_start_matches('$') == name {
            properties.push(view, SEMANTIC_TOKEN_PROPERTY);
        }
        true
    });
    if let Some(summary) = properties.finish() {
        return Some(summary);
    }

    let mut constants = MemberAccumulator::default();
    resolver.visit_constant_ids(receiver, name, |view| {
        if is_public_instance_member(view) && view.name() == name {
            let token_type = if view.kind() == SymbolKind::EnumCase {
                SEMANTIC_TOKEN_ENUM_MEMBER
            } else {
                SEMANTIC_TOKEN_PROPERTY
            };
            constants.push(view, token_type);
        }
        true
    });
    if let Some(summary) = constants.finish() {
        return Some(summary);
    }

    let mut methods = MemberAccumulator::default();
    resolver.visit_method_ids(receiver, name, |view| {
        if is_public_instance_member(view) {
            methods.push(view, SEMANTIC_TOKEN_METHOD);
        }
        true
    });
    if let Some(summary) = methods.finish() {
        return Some(summary);
    }

    if !name.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    let mut getters = MemberAccumulator::default();
    for prefix in ["get", "is", "has"] {
        let candidate = format!("{prefix}{name}");
        resolver.visit_method_ids(receiver, &candidate, |view| {
            if is_public_instance_member(view)
                && eq_ignore_case(&twig_attribute_name(view.name()), name)
            {
                getters.push(view, SEMANTIC_TOKEN_PROPERTY);
            }
            true
        });
    }
    getters.finish()
}

fn classify_php_type_view(snapshot: &Snapshot, view: SymbolView<'_>) -> (u32, u32) {
    let flags = view.flags();
    let (kind, combined, default_library) = if flags.has(Flags::CLASS_ALIAS)
        && let Some(resolved) = snapshot.class_alias_target(view.id())
    {
        let mut combined = resolved.flags;
        if flags.has(Flags::DEPRECATED) {
            combined |= Flags::DEPRECATED;
        }
        let default_library =
            combined.has(Flags::GENERATED_STUB) || resolved.path.starts_with("phpstub://");
        (resolved.kind, combined, default_library)
    } else {
        let default_library =
            flags.has(Flags::GENERATED_STUB) || view.path().starts_with("phpstub://");
        (view.kind(), flags, default_library)
    };
    let token_type = match kind {
        SymbolKind::Interface => SEMANTIC_TOKEN_INTERFACE,
        SymbolKind::Trait => SEMANTIC_TOKEN_TYPE,
        SymbolKind::Enum => SEMANTIC_TOKEN_ENUM,
        _ => SEMANTIC_TOKEN_CLASS,
    };
    let mut modifiers = 0;
    if combined.has(Flags::ABSTRACT) {
        modifiers |= SEMANTIC_MODIFIER_ABSTRACT;
    }
    if combined.has(Flags::DEPRECATED) {
        modifiers |= SEMANTIC_MODIFIER_DEPRECATED;
    }
    if default_library {
        modifiers |= SEMANTIC_MODIFIER_DEFAULT_LIBRARY;
    }
    (token_type, modifiers)
}

// -- syntax helpers ----------------------------------------------------------

fn direct_child(node: &SyntaxNode, kind: Kind) -> Option<SyntaxNode> {
    node.children().find(|child| child.kind() == kind)
}

fn token_after(node: &SyntaxNode, after: Kind, kind: Kind) -> Option<SyntaxToken> {
    let mut seen = false;
    for element in node.children_with_tokens() {
        let Some(token) = element.into_token() else {
            continue;
        };
        if token.kind() == after {
            seen = true;
            continue;
        }
        if seen && token.kind() == kind {
            return Some(token);
        }
    }
    None
}

fn literal_name_parts(node: &SyntaxNode) -> Option<(String, TextRange)> {
    if let Some(token) = TwigLiteralName::cast(node.clone()).and_then(|literal| literal.name()) {
        let text = token.text();
        return (!text.is_empty()).then(|| (text.to_owned(), token.text_range()));
    }
    let text = node.text_string();
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| (trimmed.to_owned(), node.range_trimmed_trivia()))
}

fn unwrap_single_expression(node: &SyntaxNode) -> Option<SyntaxNode> {
    let mut current = node.clone();
    while current.kind() == TWIG_EXPRESSION {
        let mut children = current.children();
        let only = children.next()?;
        if children.next().is_some() {
            return None;
        }
        current = only;
    }
    Some(current)
}

fn unwrap_single_name(node: &SyntaxNode) -> Option<SyntaxNode> {
    let mut current = node.clone();
    while matches!(current.kind(), TWIG_EXPRESSION | TWIG_OPERAND) {
        let mut children = current.children();
        let only = children.next()?;
        if children.next().is_some() {
            return None;
        }
        current = only;
    }
    (current.kind() == TWIG_LITERAL_NAME).then_some(current)
}

fn collect_direct_hash_keys(container: &SyntaxNode) -> Vec<String> {
    let Some(hash) = twigquery::iterate_nodes(container, &[TWIG_LITERAL_HASH]).next() else {
        return Vec::new();
    };
    let Some(items) = direct_child(&hash, TWIG_LITERAL_HASH_ITEMS) else {
        return Vec::new();
    };
    let mut keys = Vec::new();
    for pair in items
        .children()
        .filter(|child| child.kind() == TWIG_LITERAL_HASH_PAIR)
    {
        let Some(key) = direct_child(&pair, TWIG_LITERAL_HASH_KEY) else {
            continue;
        };
        if let Some(string) = direct_child(&key, TWIG_LITERAL_STRING) {
            if twigquery::string_is_static(&string)
                && let Some(value) = twigquery::string_value(&string)
                && !value.is_empty()
            {
                keys.push(value);
            }
        } else if key.children().next().is_none()
            && let Some(word) = key.child_token_of_kind(TK_WORD)
        {
            keys.push(word.text().to_owned());
        }
    }
    keys
}

fn twig_component_tag_parts(token: &SyntaxToken) -> Option<(&str, TextRange)> {
    let text = token.text();
    let prefix = text.get(..TWIG_PREFIX.len())?;
    if !prefix.eq_ignore_ascii_case(TWIG_PREFIX) {
        return None;
    }
    let rest = &text[TWIG_PREFIX.len()..];
    if rest.is_empty() {
        return None;
    }
    let range = token.text_range();
    Some((
        rest,
        TextRange::new(range.start() + TextSize::of(TWIG_PREFIX), range.end()),
    ))
}

fn offset_range(range: TextRange, base: TextSize) -> TextRange {
    TextRange::new(range.start() + base, range.end() + base)
}

fn qualified_name_segments(raw: &str, base: TextSize) -> Vec<TextRange> {
    let bytes = raw.as_bytes();
    let mut segments = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        while index < bytes.len() && bytes[index] == b'\\' {
            index += 1;
        }
        let start = index;
        while index < bytes.len() && bytes[index] != b'\\' {
            index += 1;
        }
        if index > start {
            segments.push(TextRange::new(
                base + TextSize::from(start as u32),
                base + TextSize::from(index as u32),
            ));
        }
    }
    segments
}

fn is_sorted_by_range(tokens: &[SemanticToken]) -> bool {
    tokens.windows(2).all(|pair| {
        pair[0].range.start() < pair[1].range.start()
            || (pair[0].range.start() == pair[1].range.start()
                && pair[0].range.end() <= pair[1].range.end())
    })
}
