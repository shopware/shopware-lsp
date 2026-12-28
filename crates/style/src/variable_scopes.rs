//! Which declaration each SCSS variable of a document refers to, following
//! Sass's block scoping.

use std::collections::HashMap;

use swlsp_parser_scss::query;
use swlsp_parser_scss::syntax::{
    SCSS_ARGUMENT, SCSS_AT_RULE, SCSS_BLOCK, SCSS_STYLESHEET, SCSS_VARIABLE,
    SCSS_VARIABLE_DECLARATION, TK_BLOCK_COMMENT, TK_COLON, TK_OPERATOR, TK_SEMICOLON,
};
use swlsp_syntax::rowan::NodeOrToken;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, SyntaxToken};
use swlsp_uriutil::filepath;

use crate::model::ByteRange;
use crate::variables::{
    Role, VariableOccurrence, VariableOccurrenceKind, at_rule_name, classify_variable,
    function_name, module_namespace, normalize_variable_name, variable_name_and_range,
};

/// How many characters of a value are kept. Maps and inline images are longer.
const MAX_VALUE_LENGTH: usize = 120;

/// What a variable name stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VariableTarget {
    /// The variable every imported stylesheet shares.
    Global,
    /// The entry of [`VariableResolution::locals`] with this index.
    Local(usize),
    /// A variable behind a `@use` namespace (`theme.$color`).
    Member { namespace: String },
    /// A variable `@use … with (…)` sets in the module of this URL.
    Configured { url: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedVariable {
    pub occurrence: VariableOccurrence,
    pub target: VariableTarget,
    /// Whether it declares its target instead of reading or reassigning it.
    pub declares: bool,
}

/// A variable that only exists in one block of the document, or in one
/// style section of a `.vue` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalVariable {
    pub name: String,
    pub scope: ByteRange,
    /// Where its declaration ends. An earlier use in the scope means an
    /// outer variable.
    pub visible_from: u32,
    /// Whether it is a parameter of a mixin, function or content block.
    pub is_parameter: bool,
}

impl LocalVariable {
    pub fn is_visible_at(&self, offset: u32) -> bool {
        self.visible_from <= offset && offset < self.scope.end
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VariableResolution {
    /// Every variable in source order.
    pub variables: Vec<ResolvedVariable>,
    /// In declaration order, so of two visible ones the later is the inner.
    pub locals: Vec<LocalVariable>,
}

/// Resolves every variable below `root`. The names of named arguments are
/// left out: they mean a parameter of the called mixin or function.
pub fn resolve_variables(path: &str, root: &SyntaxNode) -> VariableResolution {
    let mut resolver = Resolver {
        path,
        exports_globals: filepath::ext(path).eq_ignore_ascii_case(".scss"),
        scopes: Vec::new(),
        result: VariableResolution::default(),
    };
    for element in root.descendants_with_tokens() {
        let node = match element {
            NodeOrToken::Node(node) => node,
            NodeOrToken::Token(token) => {
                if token.kind() == TK_BLOCK_COMMENT {
                    resolver.interpolations(&token);
                }
                continue;
            }
        };
        if node.kind() == SCSS_VARIABLE {
            resolver.variable(&node);
        } else if let Some(flow_control) = scope_kind(&node) {
            resolver.enter(&node, flow_control);
        }
    }
    resolver.result
}

/// Whether `node` opens a scope, and if so whether it is one of flow
/// control, which assigns to outer variables instead of shadowing them.
fn scope_kind(node: &SyntaxNode) -> Option<bool> {
    let flow_control = |rule: &SyntaxNode| {
        matches!(
            at_rule_name(rule).as_str(),
            "if" | "else" | "each" | "for" | "while"
        )
    };
    match node.kind() {
        SCSS_STYLESHEET => Some(false),
        // The rule itself is the scope of its parameters or loop variables.
        SCSS_AT_RULE => Some(flow_control(node)),
        SCSS_BLOCK => Some(
            node.parent()
                .is_some_and(|rule| rule.kind() == SCSS_AT_RULE && flow_control(&rule)),
        ),
        _ => None,
    }
}

struct Scope {
    range: ByteRange,
    top_level: bool,
    flow_control: bool,
    /// The target and visibility of each normalized name declared here.
    names: HashMap<String, (VariableTarget, u32)>,
}

struct Resolver<'a> {
    path: &'a str,
    /// Whether the top level of the document is visible to other files.
    exports_globals: bool,
    /// The scopes around the current node, innermost last.
    scopes: Vec<Scope>,
    result: VariableResolution,
}

impl Resolver<'_> {
    fn enter(&mut self, node: &SyntaxNode, flow_control: bool) {
        let range = ByteRange::from(node.text_range());
        self.leave(range.start);
        self.scopes.push(Scope {
            range,
            top_level: node.kind() == SCSS_STYLESHEET,
            flow_control,
            names: HashMap::new(),
        });
    }

    /// Drops the scopes that end before `offset`.
    fn leave(&mut self, offset: u32) {
        while self
            .scopes
            .last()
            .is_some_and(|scope| scope.range.end <= offset)
        {
            self.scopes.pop();
        }
    }

    /// The variables in a block comment, which Sass writes to the CSS.
    fn interpolations(&mut self, token: &SyntaxToken) {
        self.leave(token.text_range().start().into());
        for range in query::interpolated_variables(token) {
            let name = token.text()[range - token.text_range().start()].trim_start_matches('$');
            self.reference(name.to_owned(), range.into());
        }
    }

    fn variable(&mut self, node: &SyntaxNode) {
        let Some((name, range)) = variable_name_and_range(node) else {
            return;
        };
        self.leave(range.start);
        match classify_variable(node) {
            Role::Reference => self.reference(name, range),
            Role::GlobalDeclaration => {
                let end = end_of(node, SCSS_VARIABLE_DECLARATION);
                let target = self.declare_global(&name, end);
                self.push(name, range, target, true);
            }
            Role::LocalDeclaration => {
                let end = end_of(node, SCSS_VARIABLE_DECLARATION);
                match self.assigned(&name, range.start) {
                    Some(target) => self.push(name, range, target, false),
                    None => self.declare_local(name, range, end, false),
                }
            }
            Role::Parameter => {
                self.declare_local(name, range, end_of(node, SCSS_ARGUMENT), true);
            }
            Role::LoopVariable => {
                let rule = node.ancestor_or_self_of_kind(SCSS_AT_RULE);
                let body = rule
                    .and_then(|rule| rule.children().find(|child| child.kind() == SCSS_BLOCK))
                    .map_or(range.end, |block| block.text_range().start().into());
                self.declare_local(name, range, body, false);
            }
            Role::ModuleMember => {
                if let Some(namespace) = module_namespace(node) {
                    self.push(name, range, VariableTarget::Member { namespace }, false);
                }
            }
            Role::ArgumentName => {
                if let Some(url) = configured_module(node) {
                    self.push(name, range, VariableTarget::Configured { url }, false);
                }
            }
        }
        if let Some(variable) = self.result.variables.last_mut()
            && variable.declares
            && variable.occurrence.range == range
        {
            variable.occurrence.value = declared_value(node);
        }
    }

    fn reference(&mut self, name: String, range: ByteRange) {
        let normalized = normalize_variable_name(&name);
        let target = self
            .scopes
            .iter()
            .rev()
            .find_map(|scope| scope.visible(&normalized, range.start))
            .unwrap_or(VariableTarget::Global);
        self.push(name, range, target, false);
    }

    /// The outer variable a declaration below the top level assigns to,
    /// `None` when it declares its own.
    fn assigned(&self, name: &str, offset: u32) -> Option<VariableTarget> {
        let normalized = normalize_variable_name(name);
        let mut flow_control_only = true;
        for scope in self.scopes.iter().rev() {
            // Only flow control at the top level assigns to the variables
            // there. Everything else shadows them.
            if scope.top_level && !flow_control_only {
                return None;
            }
            if let Some(target) = scope.visible(&normalized, offset) {
                return Some(target);
            }
            flow_control_only &= scope.flow_control;
        }
        None
    }

    fn declare_global(&mut self, name: &str, visible_from: u32) -> VariableTarget {
        let normalized = normalize_variable_name(name);
        let top_level = self.scopes.iter().position(|scope| scope.top_level);
        if let Some((target, _)) = top_level.and_then(|top| self.scopes[top].names.get(&normalized))
        {
            return target.clone();
        }
        let target = match top_level {
            Some(top) if !self.exports_globals => self.new_local(name, top, visible_from, false),
            _ => VariableTarget::Global,
        };
        if let Some(top) = top_level {
            self.scopes[top]
                .names
                .insert(normalized, (target.clone(), visible_from));
        }
        target
    }

    fn declare_local(
        &mut self,
        name: String,
        range: ByteRange,
        visible_from: u32,
        is_parameter: bool,
    ) {
        let Some(scope) = self.scopes.len().checked_sub(1) else {
            return;
        };
        let target = self.new_local(&name, scope, visible_from, is_parameter);
        self.scopes[scope].names.insert(
            normalize_variable_name(&name),
            (target.clone(), visible_from),
        );
        self.push(name, range, target, true);
    }

    fn new_local(
        &mut self,
        name: &str,
        scope: usize,
        visible_from: u32,
        is_parameter: bool,
    ) -> VariableTarget {
        self.result.locals.push(LocalVariable {
            name: name.to_owned(),
            scope: self.scopes[scope].range,
            visible_from,
            is_parameter,
        });
        VariableTarget::Local(self.result.locals.len() - 1)
    }

    fn push(&mut self, name: String, range: ByteRange, target: VariableTarget, declares: bool) {
        let kind = match (&target, declares) {
            (_, false) => VariableOccurrenceKind::Reference,
            (VariableTarget::Global, true) => VariableOccurrenceKind::GlobalDeclaration,
            (_, true) => VariableOccurrenceKind::LocalBinding,
        };
        self.result.variables.push(ResolvedVariable {
            occurrence: VariableOccurrence {
                name,
                file: self.path.to_owned(),
                range,
                kind,
                ..VariableOccurrence::default()
            },
            target,
            declares,
        });
    }
}

impl Scope {
    fn visible(&self, normalized: &str, offset: u32) -> Option<VariableTarget> {
        self.names
            .get(normalized)
            .filter(|(_, visible_from)| *visible_from <= offset)
            .map(|(target, _)| target.clone())
    }
}

/// What the declaration or parameter default at or around `variable` assigns, on one
/// line and without flags such as `!default`.
pub(crate) fn declared_value(variable: &SyntaxNode) -> String {
    let Some(container) = variable
        .ancestors()
        .find(|node| matches!(node.kind(), SCSS_VARIABLE_DECLARATION | SCSS_ARGUMENT))
    else {
        return String::new();
    };
    let mut value = String::new();
    let mut space = false;
    let mut length = 0;
    let assigned = container
        .children_with_tokens()
        .skip_while(|element| element.kind() != TK_COLON)
        .skip(1);
    let tokens = assigned.flat_map(|element| match element {
        NodeOrToken::Token(token) => vec![token],
        NodeOrToken::Node(node) => node
            .descendants_with_tokens()
            .filter_map(NodeOrToken::into_token)
            .collect(),
    });
    for token in tokens {
        if token.kind().is_trivia() {
            space = true;
            continue;
        }
        if token.kind() == TK_SEMICOLON || (token.kind() == TK_OPERATOR && token.text() == "!") {
            break;
        }
        if space && !value.is_empty() {
            value.push(' ');
        }
        space = false;
        for char in token.text().chars() {
            if length == MAX_VALUE_LENGTH {
                value.push('…');
                return value;
            }
            value.push(char);
            length += 1;
        }
    }
    value
}

/// The end of the nearest node of `kind` around `variable`.
fn end_of(variable: &SyntaxNode, kind: swlsp_syntax::Kind) -> u32 {
    variable
        .ancestor_or_self_of_kind(kind)
        .unwrap_or_else(|| variable.clone())
        .text_range()
        .end()
        .into()
}

/// The URL of the module whose variable a name in `with (…)` sets.
fn configured_module(variable: &SyntaxNode) -> Option<String> {
    let rule = variable.ancestor_or_self_of_kind(SCSS_AT_RULE)?;
    if !matches!(at_rule_name(&rule).as_str(), "use" | "forward")
        || !function_name(variable, "with")
    {
        return None;
    }
    rule.children().find_map(|node| query::string_value(&node))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each variable as `line:name=target`, with `!` behind a declaration
    /// and the declaring line of a local variable as its target.
    fn resolved(path: &str, source: &str, root: &SyntaxNode) -> Vec<String> {
        let resolution = resolve_variables(path, root);
        let line = |variable: &ResolvedVariable| {
            source[..variable.occurrence.range.start as usize]
                .matches('\n')
                .count()
        };
        resolution
            .variables
            .iter()
            .map(|variable| {
                let target = match &variable.target {
                    VariableTarget::Global => "global".to_owned(),
                    VariableTarget::Local(_) => resolution
                        .variables
                        .iter()
                        .find(|other| other.declares && other.target == variable.target)
                        .map(|other| line(other).to_string())
                        .unwrap(),
                    VariableTarget::Member { namespace } => format!("{namespace}."),
                    VariableTarget::Configured { url } => format!("with {url}"),
                };
                let declares = if variable.declares { "!" } else { "" };
                format!(
                    "{}:{}={target}{declares}",
                    line(variable),
                    variable.occurrence.name
                )
            })
            .collect()
    }

    fn scss(source: &str) -> Vec<String> {
        resolved(
            "/project/a.scss",
            source,
            &swlsp_parser_scss::parse(source).root(),
        )
    }

    #[test]
    fn blocks_shadow_outer_variables() {
        assert_eq!(
            scss(
                "$a: 1;
.x { b: $a;
$a: $a + 1;
b: $a;
.y { $a: 2; b: $a; } }
.z { b: $a; }"
            ),
            [
                "0:a=global!",
                "1:a=global",
                "2:a=2!",
                "2:a=global",
                "3:a=2",
                "4:a=2",
                "4:a=2",
                "5:a=global",
            ]
        );
    }

    #[test]
    fn flow_control_assigns_to_outer_variables() {
        assert_eq!(
            scss(
                "$a: 1;
@if $a { $a: 2; $b: 3; c: $b; }
@else { $a: 3; }
.x { $c: 1;
@while $c { $c: 2; $a: 4; } b: $c; }"
            ),
            [
                "0:a=global!",
                "1:a=global",
                "1:a=global",
                "1:b=1!",
                "1:b=1",
                "2:a=global",
                "3:c=3!",
                "4:c=3",
                "4:c=3",
                "4:a=4!",
                "4:c=3",
            ]
        );
    }

    #[test]
    fn parameters_and_loop_variables_are_local_to_their_rule() {
        assert_eq!(
            scss(
                "@mixin m($a, $b: $a) { c: $a; $b: 1; }
@function f($a) { @return $a; }
@each $k, $v in $k { c: $v; }
@for $i from 1 through $i { c: $i; }
@include m($a, $b: $a) using ($s) { c: $s; }
.x { c: $a $s; $forced: 1 !global; }"
            ),
            [
                "0:a=0!",
                "0:b=0!",
                "0:a=0",
                "0:a=0",
                "0:b=0",
                "1:a=1!",
                "1:a=1",
                "2:k=2!",
                "2:v=2!",
                "2:k=global",
                "2:v=2",
                "3:i=3!",
                "3:i=global",
                "3:i=3",
                "4:a=global",
                "4:a=global",
                "4:s=4!",
                "4:s=4",
                "5:a=global",
                "5:s=global",
                "5:forced=global!",
            ]
        );
    }

    #[test]
    fn modules_and_interpolated_strings() {
        assert_eq!(
            scss(
                "@use \"theme\" with ($size: $x);
.x { $l: 1; a: theme.$size; b: \"#{$l} #{$x}\"; }"
            ),
            [
                "0:size=with theme",
                "0:x=global",
                "1:l=1!",
                "1:size=theme.",
                "1:l=1",
                "1:x=global",
            ]
        );
    }

    #[test]
    fn default_values_and_block_comments_use_variables() {
        assert_eq!(
            scss(
                "@mixin m($a: $x, $b: f($a, $c: $y), $d: g($z)) { /*! #{$a} $b */ }
// #{$a}
/* #{$x} */"
            ),
            [
                "0:a=0!",
                "0:x=global",
                "0:b=0!",
                "0:a=0",
                "0:y=global",
                "0:d=0!",
                "0:z=global",
                "0:a=0",
                "2:x=global",
            ]
        );
    }

    #[test]
    fn declarations_carry_their_value() {
        let long = format!("$long: \"{}\";", "x".repeat(200));
        let source = format!(
            "$a: 1px   solid // note
  rgba($b, .5) !default;
$map: (
  a: 1,
  b: (c: 2)
);
@mixin m($p, $q: $a + 1) {{ $empty: ; }}
{long}"
        );
        let root = swlsp_parser_scss::parse(&source).root();
        let resolution = resolve_variables("/project/a.scss", &root);
        let values: Vec<(&str, &str)> = resolution
            .variables
            .iter()
            .filter(|variable| variable.declares)
            .map(|variable| {
                let occurrence = &variable.occurrence;
                (occurrence.name.as_str(), occurrence.value.as_str())
            })
            .collect();
        let shortened = format!("\"{}…", "x".repeat(119));
        assert_eq!(
            values,
            [
                ("a", "1px solid rgba($b, .5)"),
                ("map", "( a: 1, b: (c: 2) )"),
                ("p", ""),
                ("q", "$a + 1"),
                ("empty", ""),
                ("long", shortened.as_str()),
            ]
        );
        assert!(
            resolution
                .variables
                .iter()
                .filter(|variable| !variable.declares)
                .all(|variable| variable.occurrence.value.is_empty())
        );
    }

    #[test]
    fn a_vue_style_section_keeps_its_variables() {
        let source = "<style lang=\"scss\">$a: 1;
.x { b: $a $b; }</style>
<style lang=\"scss\">.y { b: $a; }</style>";
        let root = swlsp_parser_vue::parse(source).tree.root();
        assert_eq!(
            resolved("/project/a.vue", source, &root),
            ["0:a=0!", "1:a=0", "1:b=global", "2:a=global"]
        );
    }
}
