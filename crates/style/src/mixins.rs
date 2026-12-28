//! Sass mixins: their definitions, the `@include` rules using them, and
//! whether the arguments of an include fit a definition.

use serde::{Deserialize, Serialize};
use swlsp_parser_scss::query;
use swlsp_parser_scss::syntax::{
    SCSS_ARGUMENT, SCSS_ARGUMENT_LIST, SCSS_AT_RULE, SCSS_BLOCK, SCSS_FUNCTION_CALL,
    SCSS_INTERPOLATION, SCSS_STYLESHEET, SCSS_VARIABLE, TK_AT_KEYWORD, TK_CLOSE_PAREN, TK_COLON,
    TK_IDENTIFIER, TK_OPERATOR, TK_SEMICOLON,
};
use swlsp_syntax::rowan::NodeOrToken;
use swlsp_syntax::{SyntaxElement, SyntaxNode, SyntaxNodeExt, SyntaxToken};
use swlsp_uriutil::filepath;

use crate::model::{ByteRange, SourcePosition};
use crate::variables::{at_rule_name, eq_ignore_case, normalize_variable_name};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixinParameter {
    /// The name without the leading `$`.
    pub name: String,
    pub has_default: bool,
    /// Whether it collects the remaining arguments (`$args...`).
    pub rest: bool,
}

/// One `@mixin` rule; `range` covers its name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixinDefinition {
    pub name: String,
    pub file: String,
    pub range: ByteRange,
    pub start: SourcePosition,
    pub end: SourcePosition,
    pub parameters: Vec<MixinParameter>,
    /// Whether the parameter list was read in full; an unfinished one says
    /// nothing about the arguments the mixin takes.
    pub complete: bool,
}

/// One `@include` rule; `range` covers the mixin name without a namespace.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixinUsage {
    pub name: String,
    pub file: String,
    pub range: ByteRange,
    pub start: SourcePosition,
    pub end: SourcePosition,
}

/// All definitions of one normalized mixin name in one file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixinDefinitionCatalog {
    pub name: String,
    pub file: String,
    pub definitions: Vec<MixinDefinition>,
}

/// All includes of one normalized mixin name in one file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixinUsageCatalog {
    pub name: String,
    pub file: String,
    pub usages: Vec<MixinUsage>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MixinArgument {
    /// The name of a named argument, without the leading `$`.
    pub name: Option<String>,
    pub range: ByteRange,
}

/// An `@include` of a live document with everything needed to check it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MixinInclude {
    pub usage: MixinUsage,
    /// The `@use` namespace in front of the name (`theme.button`).
    pub namespace: Option<String>,
    pub arguments: Vec<MixinArgument>,
    /// Whether an argument is a list or map spread with `...`.
    pub spread: bool,
    /// Whether the rule was read in full.
    pub complete: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MixinAnalysis {
    pub definitions: Vec<MixinDefinition>,
    pub includes: Vec<MixinInclude>,
}

/// Why the arguments of an include do not fit a mixin. Sass refuses to
/// compile each of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArgumentMismatch {
    /// A parameter without a default value gets no argument.
    Missing { parameter: String },
    /// A named argument the mixin has no parameter for.
    Unknown { name: String, range: ByteRange },
    /// A positional argument beyond the last parameter.
    Surplus { range: ByteRange },
    /// A named argument whose parameter a positional one already fills.
    Duplicate { name: String, range: ByteRange },
}

/// The Shopware application a stylesheet is compiled for. The two never see
/// each other's mixins.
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

/// Every mixin definition and include below `root`, in source order.
pub fn analyze_mixins(path: &str, root: &SyntaxNode) -> MixinAnalysis {
    let mut analysis = MixinAnalysis::default();
    for rule in root.descendants() {
        if rule.kind() != SCSS_AT_RULE {
            continue;
        }
        match at_rule_name(&rule).as_str() {
            "mixin" => analysis.definitions.extend(definition(path, &rule)),
            "include" => analysis.includes.extend(include(path, &rule)),
            _ => {}
        }
    }
    analysis
}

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

/// Checks `include` against `definition`, empty when Sass accepts it.
pub fn argument_mismatches(
    include: &MixinInclude,
    definition: &MixinDefinition,
) -> Vec<ArgumentMismatch> {
    if !include.complete || !definition.complete {
        return Vec::new();
    }
    let parameters: Vec<&MixinParameter> = definition
        .parameters
        .iter()
        .filter(|parameter| !parameter.rest)
        .collect();
    let has_rest = parameters.len() < definition.parameters.len();
    let mut filled = vec![false; parameters.len()];
    let mut result = Vec::new();
    let positional = include.arguments.iter().filter(|arg| arg.name.is_none());
    for (position, argument) in positional.enumerate() {
        match filled.get_mut(position) {
            Some(slot) => *slot = true,
            None if has_rest => {}
            None => result.push(ArgumentMismatch::Surplus {
                range: argument.range,
            }),
        }
    }
    for argument in &include.arguments {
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
    if !include.spread {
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

fn definition(path: &str, rule: &SyntaxNode) -> Option<MixinDefinition> {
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
            parameters.push(MixinParameter {
                name,
                has_default,
                rest: !has_default && is_spread(&argument),
            });
        }
    }
    Some(MixinDefinition {
        name: name.text().to_owned(),
        file: path.to_owned(),
        range: name.text_range().into(),
        parameters,
        complete,
        ..MixinDefinition::default()
    })
}

fn include(path: &str, rule: &SyntaxNode) -> Option<MixinInclude> {
    let head = named_rule_head(rule)?;
    let namespace = head.namespace.clone();
    let mut complete = head.ends_cleanly;
    let (name, list) = head.into_parts()?;
    let mut arguments = Vec::new();
    let mut spread = false;
    if let Some(list) = list {
        complete &= is_closed(&list);
        for argument in list
            .children()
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
            arguments.push(MixinArgument { name, range });
        }
    }
    Some(MixinInclude {
        usage: MixinUsage {
            name: name.text().to_owned(),
            file: path.to_owned(),
            range: name.text_range().into(),
            ..MixinUsage::default()
        },
        namespace,
        arguments,
        spread,
        complete,
    })
}

/// What follows `@mixin` or `@include`: `name`, `name(…)` or `module.name(…)`.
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

    fn analyze(source: &str) -> MixinAnalysis {
        analyze_mixins("/project/a.scss", &swlsp_parser_scss::parse(source).root())
    }

    fn mismatches(source: &str) -> Vec<ArgumentMismatch> {
        let analysis = analyze(source);
        argument_mismatches(&analysis.includes[0], &analysis.definitions[0])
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
        let includes = analyze(source).includes;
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
            assert_eq!(analyze(source), MixinAnalysis::default(), "{source}");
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
