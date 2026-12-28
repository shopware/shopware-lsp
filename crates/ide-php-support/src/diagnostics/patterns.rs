//! Data-driven PHP rule templates for common diagnostic + autofix shapes.
//!
//! Plug any of these into a [`crate::diagnostics::PhpRuleSet`] to add
//! diagnostics and import-aware autofixes from static tables rather than
//! bespoke AST walkers.

use swlsp_lsp::{BoxError, Problem, RuleSpec, TextDocument};
use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::PHP_STRING;
use swlsp_syntax::SyntaxNodeExt;
use swlsp_textutil::{eq_ignore_case, lowercase};

use crate::diagnostics::common::{call_target_name, local_call_argument, unwrap_php_parentheses};
use crate::diagnostics::rules::{PhpRule, PhpRuleContext};
use crate::inspections::{PhpEditPlan, PhpSnippet, ProblemPhpEditExt, class_constant_fix};

// ---------------------------------------------------------------------------
// 1. Disallowed or renamed global PHP functions

/// One entry of [`FunctionCallRule`]: matches global PHP function calls by name.
#[derive(Debug, Clone, Copy)]
pub struct FunctionCallSpec {
    pub rule: RuleSpec,
    /// Lowercase global function names (e.g. `&["var_dump", "dd", "dump"]`).
    pub names: &'static [&'static str],
    /// Diagnostic message template; `{name}` is replaced with the matched
    /// function name.
    pub message: &'static str,
    /// Optional safe replacement function name (e.g. `Some("new_func")`); when
    /// set, offers a preferred [`PhpEditPlan`] renaming the call target.
    pub replacement: Option<&'static str>,
}

/// Reports global PHP function calls matching a static table of
/// [`FunctionCallSpec`]s, skipping namespaced calls and method calls.
pub struct FunctionCallRule {
    specs: &'static [FunctionCallSpec],
    rules: &'static [RuleSpec],
}

impl FunctionCallRule {
    pub const fn new(specs: &'static [FunctionCallSpec], rules: &'static [RuleSpec]) -> Self {
        Self { specs, rules }
    }
}

impl PhpRule for FunctionCallRule {
    fn rules(&self) -> &'static [RuleSpec] {
        self.rules
    }

    fn check(&self, ctx: &PhpRuleContext<'_>, out: &mut Vec<Problem>) -> Result<(), BoxError> {
        for call in ctx.function_calls() {
            ctx.ctx.check()?;
            let Some(name) = ctx.global_function_name(call) else {
                continue;
            };
            let Some(spec) = self
                .specs
                .iter()
                .find(|spec| spec.names.contains(&name.as_str()))
            else {
                continue;
            };
            let Some(target) = call_target_name(call) else {
                continue;
            };
            let mut problem = Problem::from_rule(
                &spec.rule,
                target.range_trimmed_trivia(),
                spec.message.replace("{name}", &name),
            )
            .with_element(call.clone());
            if let Some(replacement) = spec.replacement {
                problem = problem.with_php_edit(
                    PhpEditPlan::new(format!("Replace {name}() with {replacement}()"))
                        .replace_node(&target, PhpSnippet::raw(replacement)),
                );
            }
            out.push(problem);
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 2. Disallowed superglobals

/// Reports references to a static list of PHP superglobals (e.g. `_GET`,
/// `_POST`, `_FILES`, `_REQUEST`).
pub struct SuperglobalRule {
    rule: &'static [RuleSpec; 1],
    /// Names without the leading `$` (e.g. `&["_GET", "_POST"]`).
    names: &'static [&'static str],
    /// Message template; `{name}` is replaced with `$<name>` (e.g. `$_GET`).
    message: &'static str,
}

impl SuperglobalRule {
    pub const fn new(
        rule: &'static [RuleSpec; 1],
        names: &'static [&'static str],
        message: &'static str,
    ) -> Self {
        Self {
            rule,
            names,
            message,
        }
    }
}

impl PhpRule for SuperglobalRule {
    fn rules(&self) -> &'static [RuleSpec] {
        self.rule.as_slice()
    }

    fn matches_document(&self, document: &TextDocument) -> bool {
        let source = document.source();
        self.names.iter().any(|name| source.contains(name))
    }

    fn check(&self, ctx: &PhpRuleContext<'_>, out: &mut Vec<Problem>) -> Result<(), BoxError> {
        for variable in ctx.variables() {
            ctx.ctx.check()?;
            let name = phpquery::variable_name(variable);
            if !self.names.contains(&name.as_str()) {
                continue;
            }
            let key = phpquery::variable_key(variable);
            out.push(
                Problem::from_rule(
                    &self.rule[0],
                    variable.range_trimmed_trivia(),
                    self.message.replace("{name}", &key),
                )
                .with_element(variable.clone()),
            );
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 3. Deprecated / renamed instance method calls (type-aware)

/// One entry of [`MethodCallRule`]: matches `$receiver->method(...)` where the
/// receiver is a subtype of `owner_class`.
#[derive(Debug, Clone, Copy)]
pub struct MethodCallSpec {
    pub rule: RuleSpec,
    /// Fully qualified class or interface of the receiver (without leading `\`).
    pub owner_class: &'static str,
    /// Method name (matched case-insensitively).
    pub method: &'static str,
    /// Diagnostic message; `{method}` is replaced with the called method name.
    pub message: &'static str,
    /// Optional replacement method name for an automatic preferred quick fix.
    pub replacement: Option<&'static str>,
}

/// Type-aware rule matching instance method calls from a static table of
/// [`MethodCallSpec`]s, with optional automatic rename fixes.
pub struct MethodCallRule {
    specs: &'static [MethodCallSpec],
    rules: &'static [RuleSpec],
}

impl MethodCallRule {
    pub const fn new(specs: &'static [MethodCallSpec], rules: &'static [RuleSpec]) -> Self {
        Self { specs, rules }
    }
}

impl PhpRule for MethodCallRule {
    fn rules(&self) -> &'static [RuleSpec] {
        self.rules
    }

    fn needs_php_index(&self) -> bool {
        true
    }

    fn check(&self, ctx: &PhpRuleContext<'_>, out: &mut Vec<Problem>) -> Result<(), BoxError> {
        for call in ctx.member_calls() {
            ctx.ctx.check()?;
            let called = phpquery::call_method_name(call);
            if called.is_empty() {
                continue;
            }
            let Some(receiver) = phpquery::call_receiver(call) else {
                continue;
            };
            for spec in self
                .specs
                .iter()
                .filter(|spec| eq_ignore_case(&called, spec.method))
            {
                if !ctx.is_subtype_of(&receiver, spec.owner_class)? {
                    continue;
                }
                let Some(target) = call_target_name(call) else {
                    continue;
                };
                let mut problem = Problem::from_rule(
                    &spec.rule,
                    target.range_trimmed_trivia(),
                    spec.message.replace("{method}", &called),
                )
                .with_element(call.clone());
                if let Some(replacement) = spec.replacement {
                    problem = problem.with_php_edit(
                        PhpEditPlan::new(format!("Replace {called}() with {replacement}()"))
                            .replace_node(&target, PhpSnippet::raw(replacement)),
                    );
                }
                out.push(problem);
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 4. Deprecated / moved static method calls (with import-aware replacement)

/// One entry of [`StaticCallRule`]: matches `Class::method(...)` (resolved
/// through `use` imports).
#[derive(Debug, Clone, Copy)]
pub struct StaticCallSpec {
    pub rule: RuleSpec,
    /// Fully qualified class name (without leading `\`).
    pub class: &'static str,
    /// Method name (matched case-insensitively).
    pub method: &'static str,
    pub message: &'static str,
    /// Optional replacement `(new_class_fqcn, new_method)` for an automatic
    /// import-aware quick fix (`clean_imports` enabled).
    pub replacement: Option<(&'static str, &'static str)>,
}

/// Reports static method calls matching a static table of [`StaticCallSpec`]s,
/// offering import-aware replacements via [`PhpEditPlan`].
pub struct StaticCallRule {
    specs: &'static [StaticCallSpec],
    rules: &'static [RuleSpec],
}

impl StaticCallRule {
    pub const fn new(specs: &'static [StaticCallSpec], rules: &'static [RuleSpec]) -> Self {
        Self { specs, rules }
    }
}

impl PhpRule for StaticCallRule {
    fn rules(&self) -> &'static [RuleSpec] {
        self.rules
    }

    fn check(&self, ctx: &PhpRuleContext<'_>, out: &mut Vec<Problem>) -> Result<(), BoxError> {
        for call in ctx.scoped_calls() {
            ctx.ctx.check()?;
            let called = phpquery::call_method_name(call);
            if called.is_empty() {
                continue;
            }
            let Some(receiver) = phpquery::call_receiver(call) else {
                continue;
            };
            let resolved_class = ctx.resolve_name(ctx.node_text(&receiver));
            for spec in self.specs.iter().filter(|spec| {
                eq_ignore_case(&called, spec.method) && eq_ignore_case(&resolved_class, spec.class)
            }) {
                let Some(target) = call_target_name(call) else {
                    continue;
                };
                let mut problem =
                    Problem::from_rule(&spec.rule, target.range_trimmed_trivia(), spec.message)
                        .with_element(call.clone());
                if let Some((new_class, new_method)) = spec.replacement {
                    let short = new_class.rsplit('\\').next().unwrap_or(new_class);
                    let plan = if eq_ignore_case(new_class, spec.class) {
                        PhpEditPlan::new(format!("Use {short}::{new_method}()"))
                            .replace_node(&target, PhpSnippet::raw(new_method))
                    } else {
                        PhpEditPlan::new(format!("Use {short}::{new_method}()"))
                            .replace_node(&receiver, PhpSnippet::class_ref(new_class))
                            .replace_node(&target, PhpSnippet::raw(new_method))
                            .clean_imports()
                    };
                    problem = problem.with_php_edit(plan);
                }
                out.push(problem);
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 5. String literal -> class constant in attribute arguments

/// One entry of [`AttributeStringConstantRule`]: replaces a literal string
/// argument of a PHP attribute with a class constant.
#[derive(Debug, Clone, Copy)]
pub struct AttributeStringConstantSpec {
    pub rule: RuleSpec,
    /// Fully qualified attribute class name (without leading `\`).
    pub attribute: &'static str,
    /// Named parameter name (e.g. `"scope"`).
    pub parameter: &'static str,
    /// Positional index fallback when passed positionally.
    pub position: usize,
    /// Map of `(literal_value, fqcn, constant_name)`.
    pub constants: &'static [(&'static str, &'static str, &'static str)],
}

/// Reports literal string arguments on matching PHP attributes where a class
/// constant holds the value, binding [`crate::inspections::ClassConstantFix`].
pub struct AttributeStringConstantRule {
    specs: &'static [AttributeStringConstantSpec],
    rules: &'static [RuleSpec],
}

impl AttributeStringConstantRule {
    pub const fn new(
        specs: &'static [AttributeStringConstantSpec],
        rules: &'static [RuleSpec],
    ) -> Self {
        Self { specs, rules }
    }
}

impl PhpRule for AttributeStringConstantRule {
    fn rules(&self) -> &'static [RuleSpec] {
        self.rules
    }

    fn check(&self, ctx: &PhpRuleContext<'_>, out: &mut Vec<Problem>) -> Result<(), BoxError> {
        for attribute in ctx.attributes() {
            ctx.ctx.check()?;
            let resolved = ctx.attribute_fqcn(attribute);
            for spec in self
                .specs
                .iter()
                .filter(|spec| eq_ignore_case(&resolved, spec.attribute))
            {
                let Some(arg) = local_call_argument(attribute, spec.parameter, spec.position)
                else {
                    continue;
                };
                let arg = unwrap_php_parentheses(&arg);
                if arg.kind() != PHP_STRING {
                    continue;
                }
                let value = phpquery::string_value(&arg);
                let Some((_, class, constant)) = spec
                    .constants
                    .iter()
                    .find(|(literal, _, _)| lowercase(literal) == lowercase(&value))
                else {
                    continue;
                };
                let short = class.rsplit('\\').next().unwrap_or(class);
                out.push(
                    Problem::from_rule(
                        &spec.rule,
                        arg.range_trimmed_trivia(),
                        format!("Use {short}::{constant} instead of '{value}'"),
                    )
                    .with_element(arg)
                    .with_fix(class_constant_fix(*class, *constant)),
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swlsp_ide::inspections::test_support::{check_diagnostics, check_only_fix};
    use swlsp_language::LanguageId;
    use swlsp_lsp::InspectionSpec;
    use swlsp_php::PhpIndex;
    use swlsp_store::{Indexer, ParsedFile};

    use crate::diagnostics::{PhpRuleSet, inputs};

    const DISALLOWED_FN_RULE: RuleSpec =
        RuleSpec::warning("test.php.fn", "Replace old_fn() with new_fn().");
    const SUPERGLOBAL_RULE: [RuleSpec; 1] = [RuleSpec::warning(
        "test.php.superglobal",
        "Use Request instead.",
    )];
    const METHOD_RULE: RuleSpec =
        RuleSpec::warning("test.php.method", "Use newRun() instead of oldRun().");
    const STATIC_RULE: RuleSpec =
        RuleSpec::warning("test.php.static", "Use NewFactory::make() instead.");
    const ATTR_RULE: RuleSpec = RuleSpec::hint("test.php.attr", "Use Scope::API constant instead.");

    const FN_SPECS: &[FunctionCallSpec] = &[FunctionCallSpec {
        rule: DISALLOWED_FN_RULE,
        names: &["old_fn"],
        message: "Use new_fn() instead of {name}()",
        replacement: Some("new_fn"),
    }];
    const FN_RULES: &[RuleSpec] = &[DISALLOWED_FN_RULE];

    const METHOD_SPECS: &[MethodCallSpec] = &[MethodCallSpec {
        rule: METHOD_RULE,
        owner_class: "App\\Service",
        method: "oldRun",
        message: "{method}() is deprecated; call newRun()",
        replacement: Some("newRun"),
    }];
    const METHOD_RULES: &[RuleSpec] = &[METHOD_RULE];

    const STATIC_SPECS: &[StaticCallSpec] = &[StaticCallSpec {
        rule: STATIC_RULE,
        class: "App\\OldFactory",
        method: "create",
        message: "Use NewFactory::make()",
        replacement: Some(("App\\NewFactory", "make")),
    }];
    const STATIC_RULES: &[RuleSpec] = &[STATIC_RULE];

    const ATTR_SPECS: &[AttributeStringConstantSpec] = &[AttributeStringConstantSpec {
        rule: ATTR_RULE,
        attribute: "App\\MyRoute",
        parameter: "scope",
        position: 0,
        constants: &[("api", "App\\Scope", "API")],
    }];
    const ATTR_RULES: &[RuleSpec] = &[ATTR_RULE];

    #[test]
    fn php_rule_set_runs_pattern_rules_with_autofixes_and_auto_revisions() {
        std::hint::black_box(swlsp_parser_php::parse as fn(&str) -> _);
        let cache = tempfile::tempdir().unwrap();
        let php = PhpIndex::open(cache.path().join("php"), None).unwrap();
        php.index(&ParsedFile::new(
            "/project/src/Service.php",
            b"<?php namespace App; class Service { public function oldRun(): void {} }".to_vec(),
        ))
        .unwrap();

        let local_only = PhpRuleSet::new(
            InspectionSpec::new("test.local", "Local.", "", &[LanguageId::Php], "test"),
            Some(php.clone()),
        )
        .with_rule(FunctionCallRule::new(FN_SPECS, FN_RULES))
        .with_rule(SuperglobalRule::new(
            &SUPERGLOBAL_RULE,
            &["_GET"],
            "Avoid {name}",
        ))
        .with_rule(StaticCallRule::new(STATIC_SPECS, STATIC_RULES))
        .with_rule(AttributeStringConstantRule::new(ATTR_SPECS, ATTR_RULES))
        .into_inspection();

        // Syntax-only rule sets report input_revision Some(0) even when PhpIndex is supplied.
        let doc = swlsp_lsp::TextDocument::new("file:///project/src/Demo.php", "<?php", 1);
        assert_eq!(local_only.input_revision(&doc), Some(0));

        // 1. Disallowed function + superglobal + static call + attribute constant.
        let before = r"<?php
namespace Demo;

use App\MyRoute;
use App\OldFactory;

#[MyRoute(scope: {|test.php.attr:'api'|})]
class Controller
{
    public function run(): void
    {
        $x = {|test.php.superglobal:$_GET|}['a'];
        {|test.php.fn:old_fn|}($x);
        \App\old_fn($x);
        OldFactory::{|test.php.static:create|}();
    }
}
";
        check_diagnostics(local_only.as_ref(), "file:///project/src/Demo.php", before);

        // Static call fix swaps class + method, adds import, and removes orphaned OldFactory import.
        let static_before = "<?php\nnamespace Demo;\n\nuse App\\OldFactory;\n\nOldFactory::{|test.php.static:create|}();\n";
        let static_after =
            "<?php\nnamespace Demo;\n\nuse App\\NewFactory;\n\nNewFactory::make();\n";
        check_only_fix(
            local_only.as_ref(),
            "file:///project/src/Demo.php",
            static_before,
            static_after,
        );

        // Attribute string constant fix imports Scope and uses Scope::API.
        let attr_before = "<?php\nnamespace Demo;\n\nuse App\\MyRoute;\n\n#[MyRoute(scope: {|test.php.attr:'api'|})]\nclass C {}\n";
        let attr_after = "<?php\nnamespace Demo;\n\nuse App\\MyRoute;\nuse App\\Scope;\n\n#[MyRoute(scope: Scope::API)]\nclass C {}\n";
        check_only_fix(
            local_only.as_ref(),
            "file:///project/src/Demo.php",
            attr_before,
            attr_after,
        );

        // 2. Semantic MethodCallRule automatically tracks PhpIndex revision.
        let semantic = PhpRuleSet::new(
            InspectionSpec::new("test.semantic", "Semantic.", "", &[LanguageId::Php], "test"),
            Some(php.clone()),
        )
        .with_rule(MethodCallRule::new(METHOD_SPECS, METHOD_RULES))
        .into_inspection();
        assert_eq!(semantic.input_revision(&doc), Some(inputs(&Some(php))));

        let method_before = "<?php\nnamespace Demo;\n\nuse App\\Service;\n\nfunction f(Service $s): void { $s->{|test.php.method:oldRun|}(); }\n";
        let method_after = "<?php\nnamespace Demo;\n\nuse App\\Service;\n\nfunction f(Service $s): void { $s->newRun(); }\n";
        check_only_fix(
            semantic.as_ref(),
            "file:///project/src/Demo.php",
            method_before,
            method_after,
        );
    }
}
