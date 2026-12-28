//! Sass mixins and functions: their definitions, the `@include` rules and
//! function calls using them, and whether the arguments of a call fit a
//! definition.

use serde::{Deserialize, Serialize};
use swlsp_parser_scss::query;
use swlsp_parser_scss::syntax::{
    SCSS_ARGUMENT, SCSS_ARGUMENT_LIST, SCSS_AT_RULE, SCSS_BLOCK, SCSS_DECLARATION,
    SCSS_FUNCTION_CALL, SCSS_INTERPOLATION, SCSS_RULE, SCSS_STYLESHEET, SCSS_VARIABLE,
    SCSS_VARIABLE_DECLARATION, TK_AT_KEYWORD, TK_BLOCK_COMMENT, TK_CLOSE_BRACE, TK_CLOSE_PAREN,
    TK_COLON, TK_IDENTIFIER, TK_LINE_BREAK, TK_LINE_COMMENT, TK_OPERATOR, TK_SEMICOLON,
    TK_WHITESPACE,
};
use swlsp_syntax::rowan::NodeOrToken;
use swlsp_syntax::{SyntaxElement, SyntaxNode, SyntaxNodeExt, SyntaxToken};
use swlsp_uriutil::filepath;

use crate::model::{ByteRange, SourcePosition};
use crate::variable_scopes::declared_value;
use crate::variables::{at_rule_name, eq_ignore_case, normalize_variable_name};

/// Mixins and functions have separate names: `@mixin size` and
/// `@function size` can exist side by side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CallableKind {
    #[default]
    Mixin,
    Function,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallableParameter {
    /// The name without the leading `$`.
    pub name: String,
    pub has_default: bool,
    /// The source of the default value on one line, cut when it is long.
    pub default: String,
    /// Whether it collects the remaining arguments (`$args...`).
    pub rest: bool,
}

/// One `@mixin` or `@function` rule; `range` covers its name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Callable {
    pub kind: CallableKind,
    pub name: String,
    pub file: String,
    pub range: ByteRange,
    pub start: SourcePosition,
    pub end: SourcePosition,
    pub parameters: Vec<CallableParameter>,
    /// The comment in front of the rule, without its markers.
    pub documentation: String,
    /// Whether the parameter list was read in full; an unfinished one says
    /// nothing about the arguments it takes.
    pub complete: bool,
}

/// One `@include` rule or function call; `range` covers the name without a
/// namespace.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallUsage {
    pub kind: CallableKind,
    pub name: String,
    pub file: String,
    pub range: ByteRange,
    pub start: SourcePosition,
    pub end: SourcePosition,
}

/// All definitions of one normalized name in one file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallableCatalog {
    pub name: String,
    pub file: String,
    pub definitions: Vec<Callable>,
}

/// All calls of one normalized name in one file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallCatalog {
    pub name: String,
    pub file: String,
    pub usages: Vec<CallUsage>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallArgument {
    /// The name of a named argument, without the leading `$`.
    pub name: Option<String>,
    pub range: ByteRange,
}

/// An `@include` or function call of a live document with everything needed
/// to check it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub usage: CallUsage,
    /// The `@use` namespace in front of the name (`theme.button`).
    pub namespace: Option<String>,
    pub arguments: Vec<CallArgument>,
    /// Whether an argument is a list or map spread with `...`.
    pub spread: bool,
    /// Whether the call was read in full.
    pub complete: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CallableAnalysis {
    pub definitions: Vec<Callable>,
    pub calls: Vec<Call>,
}

/// Why the arguments of a call do not fit a definition. Sass refuses to
/// compile each of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArgumentMismatch {
    /// A parameter without a default value gets no argument.
    Missing { parameter: String },
    /// A named argument there is no parameter for.
    Unknown { name: String, range: ByteRange },
    /// A positional argument beyond the last parameter.
    Surplus { range: ByteRange },
    /// A named argument whose parameter a positional one already fills.
    Duplicate { name: String, range: ByteRange },
}

/// The Shopware application a stylesheet is compiled for. The two never see
/// each other's definitions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleArea {
    Administration,
    Storefront,
}

impl StyleArea {
    /// The application of `path`, `None` for a stylesheet outside both.
    pub fn of(path: &str) -> Option<Self> {
        let path = path.replace('\\', "/");
        if path.contains("/app/administration/") {
            Some(Self::Administration)
        } else if path.contains("/app/storefront/") {
            Some(Self::Storefront)
        } else {
            None
        }
    }
}

/// Whether styles of `left` and `right` can end up in one stylesheet.
pub fn shares_style_area(left: &str, right: &str) -> bool {
    match (StyleArea::of(left), StyleArea::of(right)) {
        (Some(left), Some(right)) => left == right,
        _ => true,
    }
}

/// Every mixin and function definition, include and function call below
/// `root`, in source order.
pub fn analyze_callables(path: &str, root: &SyntaxNode) -> CallableAnalysis {
    let mut analysis = CallableAnalysis::default();
    for node in root.descendants() {
        if node.kind() == SCSS_FUNCTION_CALL {
            analysis.calls.extend(function_call(path, &node));
        }
        if node.kind() != SCSS_AT_RULE {
            continue;
        }
        match at_rule_name(&node).as_str() {
            "mixin" => analysis
                .definitions
                .extend(definition(path, CallableKind::Mixin, &node)),
            "function" => {
                analysis
                    .definitions
                    .extend(definition(path, CallableKind::Function, &node))
            }
            "include" => analysis.calls.extend(include(path, &node)),
            _ => {}
        }
    }
    analysis
}

/// Functions that stay CSS or that Sass treats specially, so that no
/// stylesheet can or does define them. They make up most calls of a
/// stylesheet and are not read as calls.
fn is_reserved_function(name: &str) -> bool {
    [
        "and",
        "calc",
        "element",
        "env",
        "expression",
        "hsl",
        "hsla",
        "if",
        "not",
        "or",
        "rgb",
        "rgba",
        "url",
        "using",
        "var",
        "with",
    ]
    .iter()
    .any(|reserved| eq_ignore_case(name, reserved))
}

/// Whether CSS or Sass itself has a function `name`. A call of it means that
/// one wherever a definition of the same name is not imported.
pub fn is_native_function(name: &str) -> bool {
    NATIVE_FUNCTIONS
        .binary_search(&normalize_variable_name(name).to_ascii_lowercase().as_str())
        .is_ok()
}

/// CSS functions and the functions Sass provides without `@use`, sorted.
const NATIVE_FUNCTIONS: &[&str] = &[
    "abs",
    "acos",
    "adjust-color",
    "adjust-hue",
    "alpha",
    "anchor",
    "anchor-size",
    "append",
    "asin",
    "atan",
    "atan2",
    "attr",
    "blackness",
    "blue",
    "blur",
    "brightness",
    "calc-size",
    "call",
    "ceil",
    "change-color",
    "circle",
    "clamp",
    "color",
    "color-mix",
    "comparable",
    "complement",
    "conic-gradient",
    "content-exists",
    "contrast",
    "contrast-color",
    "cos",
    "counter",
    "counters",
    "cross-fade",
    "cubic-bezier",
    "darken",
    "desaturate",
    "device-cmyk",
    "drop-shadow",
    "ellipse",
    "exp",
    "fade-in",
    "fade-out",
    "feature-exists",
    "fit-content",
    "floor",
    "format",
    "function-exists",
    "get-function",
    "global-variable-exists",
    "grayscale",
    "green",
    "hue",
    "hue-rotate",
    "hwb",
    "hypot",
    "ie-hex-str",
    "image",
    "image-set",
    "index",
    "inset",
    "inspect",
    "invert",
    "is-bracketed",
    "is-superselector",
    "join",
    "keywords",
    "lab",
    "layer",
    "lch",
    "leader",
    "length",
    "light-dark",
    "lighten",
    "lightness",
    "linear",
    "linear-gradient",
    "list-separator",
    "local",
    "log",
    "map-get",
    "map-has-key",
    "map-keys",
    "map-merge",
    "map-remove",
    "map-values",
    "matrix",
    "matrix3d",
    "max",
    "min",
    "minmax",
    "mix",
    "mixin-exists",
    "mod",
    "nth",
    "oklab",
    "oklch",
    "opacify",
    "opacity",
    "paint",
    "path",
    "percentage",
    "perspective",
    "polygon",
    "pow",
    "quote",
    "radial-gradient",
    "random",
    "ray",
    "rect",
    "red",
    "rem",
    "repeat",
    "repeating-conic-gradient",
    "repeating-linear-gradient",
    "repeating-radial-gradient",
    "rotate",
    "rotate3d",
    "rotatex",
    "rotatey",
    "rotatez",
    "round",
    "saturate",
    "saturation",
    "scale",
    "scale-color",
    "scale3d",
    "scalex",
    "scaley",
    "scalez",
    "scroll",
    "selector",
    "selector-append",
    "selector-extend",
    "selector-nest",
    "selector-parse",
    "selector-replace",
    "selector-unify",
    "sepia",
    "set-nth",
    "shape",
    "sibling-count",
    "sibling-index",
    "sign",
    "simple-selectors",
    "sin",
    "skew",
    "skewx",
    "skewy",
    "sqrt",
    "steps",
    "str-index",
    "str-insert",
    "str-length",
    "str-slice",
    "style",
    "supports",
    "symbols",
    "tan",
    "target-counter",
    "target-counters",
    "target-text",
    "to-lower-case",
    "to-upper-case",
    "translate",
    "translate3d",
    "translatex",
    "translatey",
    "translatez",
    "transparentize",
    "type-of",
    "unique-id",
    "unit",
    "unitless",
    "unquote",
    "variable-exists",
    "view",
    "whiteness",
    "xywh",
    "zip",
];

/// The URL each `@use` namespace of the document stands for, `None` as the
/// namespace for `as *`. The stylesheets of a `.vue` file are read too.
pub fn module_namespaces(root: &SyntaxNode) -> Vec<(Option<String>, String)> {
    // A stylesheet is the root of a `.scss` file and part of a section of a
    // `.vue` file.
    let sections = std::iter::once(root.clone())
        .chain(root.children())
        .chain(root.children().flat_map(|section| section.children()))
        .filter(|node| node.kind() == SCSS_STYLESHEET);
    sections
        .flat_map(|stylesheet| stylesheet.children())
        .filter(|rule| rule.kind() == SCSS_AT_RULE && at_rule_name(rule) == "use")
        .filter_map(|rule| {
            let url = rule
                .children()
                .find_map(|node| query::string_value(&node))?;
            let mut alias = significant(&rule)
                .skip_while(|element| {
                    !matches!(element, NodeOrToken::Token(token)
                        if token.kind() == TK_IDENTIFIER && eq_ignore_case(token.text(), "as"))
                })
                .skip(1);
            let namespace = match alias.next() {
                Some(NodeOrToken::Token(token)) if token.kind() == TK_IDENTIFIER => {
                    Some(token.text().to_owned())
                }
                Some(NodeOrToken::Token(token))
                    if token.kind() == TK_OPERATOR && token.text() == "*" =>
                {
                    None
                }
                _ => Some(module_name(&url).to_owned()),
            };
            Some((namespace, url))
        })
        .collect()
}

/// Whether `file` can be the stylesheet a `@use` of `url` loads, judged by
/// its name (`_name.scss`, or `name/_index.scss`).
pub fn is_module_file(file: &str, url: &str) -> bool {
    let base = filepath::base(file);
    let name = module_name(&base);
    name == module_name(url)
        || (name == "index" && filepath::base(&filepath::dir(file)) == module_name(url))
}

/// The last component of a module URL without the partial's underscore and
/// the extension, or the built-in module's name (`sass:map`).
fn module_name(url: &str) -> &str {
    let name = url.rsplit(['/', ':']).next().unwrap_or(url);
    let name = name.strip_prefix('_').unwrap_or(name);
    name.split('.').next().unwrap_or(name)
}

/// Checks `call` against `definition`, empty when Sass accepts it.
pub fn argument_mismatches(call: &Call, definition: &Callable) -> Vec<ArgumentMismatch> {
    if !call.complete || !definition.complete {
        return Vec::new();
    }
    let parameters: Vec<&CallableParameter> = definition
        .parameters
        .iter()
        .filter(|parameter| !parameter.rest)
        .collect();
    let has_rest = parameters.len() < definition.parameters.len();
    let mut filled = vec![false; parameters.len()];
    let mut result = Vec::new();
    let positional = call.arguments.iter().filter(|arg| arg.name.is_none());
    for (position, argument) in positional.enumerate() {
        match filled.get_mut(position) {
            Some(slot) => *slot = true,
            None if has_rest => {}
            None => result.push(ArgumentMismatch::Surplus {
                range: argument.range,
            }),
        }
    }
    for argument in &call.arguments {
        let Some(name) = &argument.name else {
            continue;
        };
        let normalized = normalize_variable_name(name);
        match parameters
            .iter()
            .position(|parameter| normalize_variable_name(&parameter.name) == normalized)
        {
            Some(index) if filled[index] => result.push(ArgumentMismatch::Duplicate {
                name: name.clone(),
                range: argument.range,
            }),
            Some(index) => filled[index] = true,
            None if has_rest => {}
            None => result.push(ArgumentMismatch::Unknown {
                name: name.clone(),
                range: argument.range,
            }),
        }
    }
    // A spread list or map may fill any of the open parameters.
    if !call.spread {
        result.extend(
            parameters
                .iter()
                .zip(&filled)
                .filter(|(parameter, filled)| !**filled && !parameter.has_default)
                .map(|(parameter, _)| ArgumentMismatch::Missing {
                    parameter: parameter.name.clone(),
                }),
        );
    }
    result
}

fn definition(path: &str, kind: CallableKind, rule: &SyntaxNode) -> Option<Callable> {
    let (name, list) = named_rule_head(rule)?.into_parts()?;
    let mut parameters = Vec::new();
    let mut complete = true;
    if let Some(list) = list {
        complete = is_closed(&list);
        for argument in list
            .children()
            .filter(|child| child.kind() == SCSS_ARGUMENT)
        {
            let Some((name, has_default)) = leading_variable(&argument) else {
                complete = false;
                continue;
            };
            parameters.push(CallableParameter {
                name,
                has_default,
                default: if has_default {
                    declared_value(&argument)
                } else {
                    String::new()
                },
                rest: !has_default && is_spread(&argument),
            });
        }
    }
    Some(Callable {
        kind,
        name: name.text().to_owned(),
        file: path.to_owned(),
        range: name.text_range().into(),
        parameters,
        documentation: documentation(rule),
        complete,
        ..Callable::default()
    })
}

/// The comment in front of `rule`: line comments directly above it, or a block
/// comment, which may be followed by an empty line.
fn documentation(rule: &SyntaxNode) -> String {
    let Some(keyword) = rule.child_token_of_kind(TK_AT_KEYWORD) else {
        return String::new();
    };
    let mut lines: Vec<String> = Vec::new();
    let mut breaks = 0;
    let mut token = keyword.prev_token();
    while let Some(current) = token {
        token = current.prev_token();
        match current.kind() {
            TK_LINE_BREAK => breaks += 1,
            TK_LINE_COMMENT => {
                // Behind code, it belongs to that code.
                let own_line = std::iter::successors(token.clone(), SyntaxToken::prev_token)
                    .find(|before| before.kind() != TK_WHITESPACE)
                    .is_none_or(|before| before.kind() == TK_LINE_BREAK);
                if breaks > 1 || !own_line {
                    break;
                }
                breaks = 0;
                let text = current.text().trim_start_matches('/');
                lines.push(text.strip_prefix(' ').unwrap_or(text).trim_end().to_owned());
            }
            TK_BLOCK_COMMENT if lines.is_empty() && breaks <= 2 => {
                let text = current
                    .text()
                    .trim_start_matches('/')
                    .trim_start_matches('*');
                let text = text.trim_end_matches('/').trim_end_matches('*');
                lines.extend(text.lines().rev().map(|line| {
                    let line = line.trim_end();
                    match line.trim_start().strip_prefix('*') {
                        Some(rest) => rest.strip_prefix(' ').unwrap_or(rest).to_owned(),
                        None => line.to_owned(),
                    }
                }));
                break;
            }
            kind if kind.is_trivia() && kind != TK_BLOCK_COMMENT => {}
            _ => break,
        }
    }
    lines.reverse();
    lines.retain(|line| !is_comment_noise(line.trim()));
    lines.dedup_by(|next, line| next.trim().is_empty() && line.trim().is_empty());
    lines.join("\n").trim_matches('\n').trim_end().to_owned()
}

/// Directives for tools and lines drawn with punctuation.
fn is_comment_noise(line: &str) -> bool {
    ["stylelint-", "scss-docs-", "@sw-package"]
        .iter()
        .any(|directive| line.starts_with(directive))
        || (line.len() > 2
            && line
                .chars()
                .all(|char| matches!(char, '=' | '-' | '*' | '#')))
}

fn include(path: &str, rule: &SyntaxNode) -> Option<Call> {
    let head = named_rule_head(rule)?;
    let namespace = head.namespace.clone();
    let ends_cleanly = head.ends_cleanly;
    let (name, list) = head.into_parts()?;
    let mut call = call(path, CallableKind::Mixin, &name, list.as_ref());
    call.namespace = namespace;
    call.complete &= ends_cleanly;
    Some(call)
}

/// The function call at `node`, `None` for what only looks like one: the
/// head of `@mixin name(…)`, a selector (`:not(…)`) or `and (…)`.
fn function_call(path: &str, node: &SyntaxNode) -> Option<Call> {
    let name = query::function_name_token(node)?;
    let list = node
        .children()
        .find(|child| child.kind() == SCSS_ARGUMENT_LIST)?;
    if is_reserved_function(name.text())
        || name.text_range().end() != significant_range(&list)?.start.into()
        || in_selector(node)
    {
        return None;
    }
    if let Some(rule) = node.parent().filter(|parent| parent.kind() == SCSS_AT_RULE)
        && matches!(
            at_rule_name(&rule).as_str(),
            "mixin" | "function" | "include"
        )
    {
        return None;
    }
    let mut namespace = None;
    if let Some(before) = name.prev_token() {
        if before.text() == "." {
            let module = before.prev_token()?;
            if module.kind() != TK_IDENTIFIER {
                return None;
            }
            namespace = Some(module.text().to_owned());
        } else if before.kind() == TK_CLOSE_BRACE {
            // `#{$prefix}name(…)` has no name to look up.
            return None;
        }
    }
    let mut call = call(path, CallableKind::Function, &name, Some(&list));
    call.namespace = namespace;
    Some(call)
}

/// Whether `node` is part of a selector and not of an interpolation in it.
fn in_selector(node: &SyntaxNode) -> bool {
    node.ancestors()
        .find(|ancestor| {
            matches!(
                ancestor.kind(),
                SCSS_INTERPOLATION
                    | SCSS_DECLARATION
                    | SCSS_VARIABLE_DECLARATION
                    | SCSS_AT_RULE
                    | SCSS_RULE
            )
        })
        .is_some_and(|ancestor| ancestor.kind() == SCSS_RULE)
}

fn call(path: &str, kind: CallableKind, name: &SyntaxToken, list: Option<&SyntaxNode>) -> Call {
    let mut arguments = Vec::new();
    let mut spread = false;
    let mut complete = list.is_none_or(is_closed);
    for argument in list
        .into_iter()
        .flat_map(|list| list.children())
        .filter(|child| child.kind() == SCSS_ARGUMENT)
    {
        let Some(range) = significant_range(&argument) else {
            complete = false;
            continue;
        };
        if is_spread(&argument) {
            spread = true;
            continue;
        }
        let name = leading_variable(&argument)
            .filter(|(_, has_value)| *has_value)
            .map(|(name, _)| name);
        arguments.push(CallArgument { name, range });
    }
    Call {
        usage: CallUsage {
            kind,
            name: name.text().to_owned(),
            file: path.to_owned(),
            range: name.text_range().into(),
            ..CallUsage::default()
        },
        namespace: None,
        arguments,
        spread,
        complete,
    }
}

/// What follows `@mixin`, `@function` or `@include`: `name`, `name(…)` or `module.name(…)`.
struct RuleHead {
    namespace: Option<String>,
    target: SyntaxElement,
    /// Whether only a block, `using (…)` or the end of the rule follows.
    ends_cleanly: bool,
}

impl RuleHead {
    /// The name token and the argument list.
    fn into_parts(self) -> Option<(SyntaxToken, Option<SyntaxNode>)> {
        match self.target {
            NodeOrToken::Token(token) => Some((token, None)),
            NodeOrToken::Node(call) => Some((
                query::function_name_token(&call)?,
                call.children()
                    .find(|child| child.kind() == SCSS_ARGUMENT_LIST),
            )),
        }
    }
}

fn named_rule_head(rule: &SyntaxNode) -> Option<RuleHead> {
    let mut elements = significant(rule)
        .skip_while(|element| element.kind() != TK_AT_KEYWORD)
        .skip(1)
        .peekable();
    let mut target = elements.next().filter(is_name_or_call)?;
    let mut namespace = None;
    if let NodeOrToken::Token(name) = &target
        && elements
            .next_if(|element| matches!(element, NodeOrToken::Token(dot) if dot.text() == "."))
            .is_some()
    {
        namespace = Some(name.text().to_owned());
        target = elements.next().filter(is_name_or_call)?;
    }
    let ends_cleanly = match elements.peek() {
        None => true,
        // `@include prefix-#{$name}` has no name to look up.
        Some(next) if next.kind() == SCSS_INTERPOLATION => return None,
        Some(NodeOrToken::Node(next)) => {
            next.kind() == SCSS_BLOCK
                || query::function_name(next).is_some_and(|name| eq_ignore_case(&name, "using"))
        }
        Some(NodeOrToken::Token(next)) => next.kind() == TK_SEMICOLON,
    };
    Some(RuleHead {
        namespace,
        target,
        ends_cleanly,
    })
}

fn is_name_or_call(element: &SyntaxElement) -> bool {
    matches!(element.kind(), TK_IDENTIFIER | SCSS_FUNCTION_CALL)
}

/// The direct children of `node` other than whitespace and comments.
fn significant(node: &SyntaxNode) -> impl Iterator<Item = SyntaxElement> + use<> {
    node.children_with_tokens()
        .filter(|element| !element.kind().is_trivia())
}

/// The tokens below `node` other than whitespace and comments.
fn significant_tokens(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> + use<> {
    node.descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .filter(|token| !token.kind().is_trivia())
}

fn significant_range(node: &SyntaxNode) -> Option<ByteRange> {
    let mut tokens = significant_tokens(node);
    let first = tokens.next()?;
    let end = tokens
        .last()
        .map_or(first.text_range().end(), |last| last.text_range().end());
    Some(ByteRange::new(
        first.text_range().start().into(),
        end.into(),
    ))
}

fn is_closed(list: &SyntaxNode) -> bool {
    list.child_token_of_kind(TK_CLOSE_PAREN).is_some()
}

/// The variable an argument starts with and whether a value follows it
/// (`$name: value`).
fn leading_variable(argument: &SyntaxNode) -> Option<(String, bool)> {
    let mut elements = significant(argument);
    let variable = elements
        .next()?
        .into_node()
        .filter(|node| node.kind() == SCSS_VARIABLE)?;
    let has_value = elements.next().is_some_and(|next| next.kind() == TK_COLON);
    Some((query::variable_name(&variable)?, has_value))
}

/// Whether an argument ends with `...`.
fn is_spread(argument: &SyntaxNode) -> bool {
    let text: String = significant_tokens(argument)
        .map(|token| token.text().to_owned())
        .collect();
    text.ends_with("...")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn analyze(source: &str) -> CallableAnalysis {
        analyze_callables("/project/a.scss", &swlsp_parser_scss::parse(source).root())
    }

    fn mismatches(source: &str) -> Vec<ArgumentMismatch> {
        let analysis = analyze(source);
        argument_mismatches(&analysis.calls[0], &analysis.definitions[0])
    }

    fn missing(name: &str) -> ArgumentMismatch {
        ArgumentMismatch::Missing {
            parameter: name.to_owned(),
        }
    }

    #[test]
    fn reads_definitions_with_their_parameters() {
        let source = "@mixin plain { a: b }\n@mixin empty() {}\n.scope { @mixin full($a, $b: (1, 2), $rest...) { @content; } }";
        let definitions = analyze(source).definitions;
        let summary: Vec<_> = definitions
            .iter()
            .map(|definition| {
                assert!(definition.complete);
                let range = definition.range.start as usize..definition.range.end as usize;
                assert_eq!(&source[range], definition.name);
                let parameters: Vec<_> = definition
                    .parameters
                    .iter()
                    .map(|parameter| {
                        (
                            parameter.name.as_str(),
                            parameter.has_default,
                            parameter.rest,
                        )
                    })
                    .collect();
                (definition.name.as_str(), parameters)
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("plain", vec![]),
                ("empty", vec![]),
                (
                    "full",
                    vec![
                        ("a", false, false),
                        ("b", true, false),
                        ("rest", false, true)
                    ]
                ),
            ]
        );
    }

    #[test]
    fn reads_includes_with_their_arguments() {
        let source = "@include plain;\n@include theme.button(1px 2px, $color: rgba(0, 0, 0, .5), $list...) using ($x) { a: b }\n@include prefix-#{$name};\n@include trailing($a, );\n@include block { a: b }";
        let includes = analyze(source).calls;
        let names: Vec<_> = includes
            .iter()
            .map(|include| include.usage.name.as_str())
            .collect();
        assert_eq!(names, ["plain", "button", "trailing", "block"]);
        assert!(includes.iter().all(|include| include.complete));

        let button = &includes[1];
        assert_eq!(button.namespace.as_deref(), Some("theme"));
        assert!(button.spread);
        let arguments: Vec<_> = button
            .arguments
            .iter()
            .map(|argument| {
                (
                    argument.name.as_deref(),
                    &source[argument.range.start as usize..argument.range.end as usize],
                )
            })
            .collect();
        assert_eq!(
            arguments,
            [
                (None, "1px 2px"),
                (Some("color"), "$color: rgba(0, 0, 0, .5)")
            ]
        );
        assert_eq!(includes[2].arguments.len(), 1);
    }

    #[test]
    fn reads_function_calls_where_sass_evaluates_them() {
        let source = "@use \"math\" as m;
$map: (a: one(1), \"b\": m.two($x: 1, $y...));
@function def($a, $b: three(1)) { @return four(five()); }
@mixin mix($a: six()) {}
.a:not(.b):hover(1)-#{seven(1)} { b: calc(1px + #{eight(1)}) var(--c) rgba(0, 0, 0, 0); c: x-#{y}no(1); }
@include mix(nine(1)) using ($x) { }
@include m.mix(1);
@if not (ten(1)) and (eleven (1)) { }
@media (min-width: twelve(md)) and (max-width: 1px) { }";
        let analysis = analyze(source);
        assert_eq!(
            analysis
                .definitions
                .iter()
                .map(|definition| (definition.kind, definition.name.as_str()))
                .collect::<Vec<_>>(),
            [
                (CallableKind::Function, "def"),
                (CallableKind::Mixin, "mix")
            ]
        );
        let calls: Vec<_> = analysis
            .calls
            .iter()
            .filter(|call| call.usage.kind == CallableKind::Function)
            .map(|call| {
                assert!(call.complete);
                call.usage.name.as_str()
            })
            .collect();
        assert_eq!(
            calls,
            [
                "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
                "twelve"
            ]
        );
        let two = &analysis.calls[1];
        assert_eq!(two.namespace.as_deref(), Some("m"));
        assert!(two.spread);
        assert_eq!(two.arguments[0].name.as_deref(), Some("x"));
    }

    #[test]
    fn native_functions_are_found_by_any_spelling() {
        assert!(NATIVE_FUNCTIONS.is_sorted());
        for name in ["scale", "translateX", "map_get", "type-of"] {
            assert!(is_native_function(name), "{name}");
        }
        assert!(!is_native_function("divide"));
    }

    #[test]
    fn definitions_carry_their_comment_and_defaults() {
        let documentation = |source: &str| {
            let mut definitions = analyze(source).definitions;
            definitions.pop().unwrap().documentation
        };
        for (source, expected) in [
            ("// One\n//\n//   two\n@mixin a {}", "One\n\n  two"),
            (
                "/// One\n/// @param {Number} $a\n@function a($a) {}",
                "One\n@param {Number} $a",
            ),
            ("$a: 1; // of $a\n// One\n@mixin a {}", "One"),
            ("$a: 1; // of $a\n@mixin a {}", ""),
            ("// Section\n\n@mixin a {}", ""),
            (
                "// scss-docs-start x\n// One\n// stylelint-disable-next-line y\n@mixin a {}",
                "One",
            ),
            (
                "/*\nOne\n\n=====\n@sw-package framework\n\nExample:\n  a\n*/\n\n@mixin a {}",
                "One\n\nExample:\n  a",
            ),
            ("/**\n * One\n *   two\n */\n@mixin a {}", "One\n  two"),
            ("/* One */ @mixin a {}", " One"),
            ("/* One */\n\n\n@mixin a {}", ""),
            ("/* One */\n.b {}\n@mixin a {}", ""),
            (".b {\n  // One\n  @mixin a {}\n}", "One"),
            ("@mixin a {}", ""),
        ] {
            assert_eq!(
                documentation(source).trim_start(),
                expected.trim_start(),
                "{source}"
            );
        }
        let definitions =
            analyze("@mixin a($b, $c: (1,\n  2), $d: map-get($m, \"x\"), $e...) {}").definitions;
        let defaults: Vec<_> = definitions[0]
            .parameters
            .iter()
            .map(|parameter| parameter.default.as_str())
            .collect();
        assert_eq!(defaults, ["", "(1, 2)", "map-get($m, \"x\")", ""]);
    }

    #[test]
    fn unfinished_rules_are_not_judged() {
        for source in [
            "@mixin a($x) {}\n@include a(",
            "@mixin a($x) {}\n@include a(1, 2, ",
            "@mixin a($x) {}\n.b { @include a\n  color: red; }",
            "@include a;\n@mixin a($x",
            "@include a;\n@mixin a(x) {}",
        ] {
            assert_eq!(mismatches(source), [], "{source}");
        }
        for source in ["@mixin", "@include", "@include theme.", "@include (1)"] {
            assert_eq!(analyze(source), CallableAnalysis::default(), "{source}");
        }
    }

    #[test]
    fn accepted_arguments_have_no_mismatch() {
        for source in [
            "@mixin a {} @include a;",
            "@mixin a {} @include a();",
            "@mixin a($x, $y: 1) {} @include a(1);",
            "@mixin a($x, $y: 1) {} @include a($y: 2, $x: 1);",
            "@mixin a($x-y) {} @include a($x_y: 1);",
            "@mixin a($x, $y) {} @include a($list...);",
            "@mixin a($x, $rest...) {} @include a(1, 2, 3, $z: 4);",
        ] {
            assert_eq!(mismatches(source), [], "{source}");
        }
    }

    #[test]
    fn rejected_arguments_are_named() {
        assert_eq!(
            mismatches("@mixin a($x, $y, $z: 1) {} @include a;"),
            [missing("x"), missing("y")]
        );
        assert_eq!(
            mismatches("@mixin a($x, $rest...) {} @include a();"),
            [missing("x")]
        );
        assert!(matches!(
            mismatches("@mixin a($x) {} @include a(1, 2);")[..],
            [ArgumentMismatch::Surplus { .. }]
        ));
        assert!(matches!(
            &mismatches("@mixin a($x: 1) {} @include a($z: 2);")[..],
            [ArgumentMismatch::Unknown { name, .. }] if name == "z"
        ));
        assert!(matches!(
            &mismatches("@mixin a($x) {} @include a(1, $x: 2);")[..],
            [ArgumentMismatch::Duplicate { name, .. }] if name == "x"
        ));
    }

    #[test]
    fn module_namespaces_follow_use_rules() {
        let parsed = swlsp_parser_scss::parse(
            "@use \"sass:map\";\n@use '../abstract/_mixins.scss';\n@use \"theme\" as t;\n@use \"base\" as *;\n@use \"config\" with ($a: 1);",
        );
        let namespaces = module_namespaces(&parsed.root());
        let namespaces: Vec<_> = namespaces
            .iter()
            .map(|(namespace, url)| (namespace.as_deref(), url.as_str()))
            .collect();
        assert_eq!(
            namespaces,
            [
                (Some("map"), "sass:map"),
                (Some("mixins"), "../abstract/_mixins.scss"),
                (Some("t"), "theme"),
                (None, "base"),
                (Some("config"), "config"),
            ]
        );
        assert!(is_module_file(
            "/p/abstract/_mixins.scss",
            "../abstract/mixins"
        ));
        assert!(is_module_file("/p/abstract/_index.scss", "../abstract"));
        assert!(!is_module_file("/p/abstract/_other.scss", "../abstract"));
    }

    #[test]
    fn administration_and_storefront_do_not_share_styles() {
        let administration = "/p/src/Resources/app/administration/src/a.scss";
        let storefront = "/p/src/Resources/app/storefront/src/a.scss";
        assert!(!shares_style_area(administration, storefront));
        assert!(shares_style_area(administration, administration));
        assert!(shares_style_area("/p/shared/a.scss", storefront));
    }
}
