# Writing Diagnostics and Autofixers

This guide is the practical cookbook for adding new diagnostics and quick fixes
to Shopware Language Server with minimal boilerplate.

For how the server schedules, caches, gates, and validates diagnostics under
the hood, see [`diagnostics-pipeline.md`](diagnostics-pipeline.md) and
[`refactoring-engine.md`](refactoring-engine.md).

## Table of contents

- [Mental model](#mental-model)
- [Choosing the right building blocks](#choosing-the-right-building-blocks)
- [1. Single-file diagnostic with a built-in edit fix](#1-single-file-diagnostic-with-a-built-in-edit-fix)
- [2. Table-driven PHP rules with `PhpRuleSet`](#2-table-driven-php-rules-with-phpruleset)
- [3. Custom PHP rules with `PhpRule` and `PhpEditPlan`](#3-custom-php-rules-with-phprule-and-phpeditplan)
- [4. Structured JS/TS and Twig/HTML rewrites (`JsEditor` and `TwigEditor`)](#4-structured-jsts-and-twightml-rewrites-jseditor-and-twigeditor)
- [5. Cross-file fixes (`EditPlan::revalidate`) and project rules (`ProjectAnalysis`)](#5-cross-file-fixes-editplanrevalidate-and-project-rules-projectanalysis)
- [6. Writing a custom `SimpleRewriteFix`](#6-writing-a-custom-simplerewritefix)
- [7. Path filtering and non-PHP rule sets](#7-path-filtering-and-non-php-rule-sets)
- [8. Registration, caching, reference docs, and tests](#8-registration-caching-reference-docs-and-tests)

## Mental model

Most new rules live in **one file** (or one entry in a static table). You do
**not** need to:

- add a separate entry in `help.rs` — `RuleSpec` carries the code, default
  severity, opt-in flag, and `RuleHelp` inline, and `Server::register_inspection`
  registers it automatically;
- write a custom `QuickFix` type or `bind` closure for standard edits —
  `analyzer_inspection`, `php_analyzer_inspection`, `PhpRuleSet::into_inspection`,
  and `BoundInspection` automatically register the shared built-in fix handlers;
- wire CLI `check`, `check --fix`, editor `source.fixAll` (code actions on save),
  MCP (`shopware_explain_diagnostic`, `shopware_apply_code_action`),
  suppression comments (`@phpstan-ignore`, `@noinspection`), or per-code
  `Fix all in file` — every registered inspection gets all of them automatically.

## Choosing the right building blocks

### Which analyzer shape?

| What you are checking | Use | Crate |
| --- | --- | --- |
| Disallowed/renamed PHP functions, superglobals, instance methods, static calls, or attribute string → class constant | Table-driven rules (`FunctionCallRule`, `SuperglobalRule`, `MethodCallRule`, `StaticCallRule`, `AttributeStringConstantRule`) inside a `PhpRuleSet` | `swlsp-ide-php-support` |
| Multiple PHP checks that share CST scans, name resolution, or semantic types | `PhpRule` implementations inside a `PhpRuleSet` | `swlsp-ide-php-support` |
| One focused check in any language (Twig, JS, YAML, JSON, XML, SCSS, PHP) | `DeclaredAnalyzer` + `ProblemAnalyzer`, registered with `analyzer_inspection` (or `php_analyzer_inspection` for PHP edits) | `swlsp-ide` / `swlsp-ide-php-support` |
| Multiple non-PHP checks sharing one parsed context | `DocumentRule<C>` + `run_document_rules` + `rule_set_definition` | `swlsp-ide` |
| One expensive per-document pass split across several separate inspections | `SharedAnalysis` + `CodeGroup` | `swlsp-ide` |
| Whole-project invariant across files (e.g. duplicate routes, cross-file privilege mismatch) | `ProjectAnalysis` wrapped in `Project::new(...)` | `swlsp-ide` |

### Which quick-fix shape?

Start at the top and only move down when the simpler option cannot express your
edit:

| Edit shape | Use | Custom `QuickFix` needed? |
| --- | --- | --- |
| Replace one node or byte range, or delete a line | `ProblemEditExt` (`with_replace_node`, `with_replace_range`, `with_delete_node_line`) | No |
| Suggest one or more replacement spellings | `ProblemEditExt` (`with_suggestion`, `with_suggestions`) | No |
| Delete a whole statement, method, or declaration safely | `Problem::with_removal(node, title)` | No |
| Multiple byte edits in one file, or output of `JsEditor` / `TwigEditor` / `Builder` | `Problem::with_edit_plan(EditPlan::new(...)...)` or `EditPlan::from_edits(title, source, &edits)` | No |
| Edit whose validity depends on another indexed file | `EditPlan::new(...)...revalidate()` | No |
| PHP class reference/constant/type/attribute/extends/implements/member/arg/param edit with import management & orphan `use` cleanup | `Problem::with_php_edit(PhpEditPlan::new(...)...)` or `Problem::with_fix(class_constant_fix(fqcn, const))` (via `php_analyzer_inspection` or `PhpRuleSet::into_inspection`) | No |
| Multi-file rewrite or bespoke lazy CST transformation | `SimpleRewriteFix` + `simple_fix(...)` in a `BoundInspection`, using `FixContext` helpers (`FixContextPhpExt`, `JsEditor`, `TwigEditor`) | Yes (one trait) |
| Interactive user prompt or editor snippet | `CommandQuickFix` (last resort — MCP cannot run editor commands) | Yes |

> **Safe-by-default rule for `preferred`:** `shopware-lsp check --fix` and the
> editor `source.fixAll` action may apply `preferred` fixes automatically. Keep
> the default (`preferred: true`) **only** when the rewrite preserves runtime
> behavior. Call `.not_preferred()` (or pass `preferred = false`) whenever the
> fix changes behavior or requires developer review.

---

## 1. Single-file diagnostic with a built-in edit fix

Put the analyzer in `crates/ide-<domain>/src/diagnostics/` and register it in
`crates/ide-<domain>/src/inspections/mod.rs`.

```rust
use std::sync::Arc;

use swlsp_ide::diagnostics::{
    DeclaredAnalyzer, PathFilter, ProblemAnalyzer, ProblemEditExt,
};
use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionSpec, Problem, RuleSpec, TextDocument};
use swlsp_parser_js::query as jsquery;
use swlsp_syntax::SyntaxNodeExt;

const NO_ALERT_RULE: RuleSpec = RuleSpec::warning(
    "shopware.javascript.no_alert",
    "Remove browser alert() calls or replace them with the notification service.",
)
.exceptions("Test files and vendor directories are skipped.")
.opt_out("Suppress intentional browser alerts with // @noinspection.");

pub struct NoAlertAnalyzer;

impl DeclaredAnalyzer for NoAlertAnalyzer {
    const INSPECTION: InspectionSpec = InspectionSpec::new(
        "shopware.javascript.no_alert",
        "Browser alert() calls in extension scripts.",
        "shopware",
        &[LanguageId::JavaScript],
        "shopware-lsp",
    );
    const RULES: &'static [RuleSpec] = &[NO_ALERT_RULE];
}

impl ProblemAnalyzer for NoAlertAnalyzer {
    fn input_revision(&self, _document: &TextDocument) -> Option<u64> {
        Some(0) // Document-only: never depends on workspace indexes.
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        let filter = PathFilter::all()
            .exclude_tests()
            .exclude_vendor()
            .extensions(&[".js", ".ts"]);
        if !filter.matches(&document.uri) || !document.source().contains("alert") {
            return Ok(Vec::new());
        }
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };

        let mut problems = Vec::new();
        for call in jsquery::iter_calls(&root, &["alert", "window.alert"]) {
            ctx.check()?;
            let Some(callee) = jsquery::call_callee(&call) else {
                continue;
            };
            problems.push(
                Problem::from_rule(
                    &NO_ALERT_RULE,
                    callee.range_trimmed_trivia(),
                    "Avoid browser alert() in extension scripts",
                )
                .with_element(call.clone())
                .with_delete_node_line("Remove alert() call", &call),
            );
        }
        Ok(problems)
    }
}
```

Register it in `crates/ide-<domain>/src/inspections/mod.rs` — one line:

```rust
use swlsp_ide::inspections::analyzer_inspection;

server.inspection(analyzer_inspection(NoAlertAnalyzer));
```

What `analyzer_inspection` gives you automatically:

- Builds the `InspectionDefinition` from `DeclaredAnalyzer::INSPECTION` + `RULES`.
- Registers `NO_ALERT_RULE.help` automatically (no `help.rs` edit).
- Attaches the 5 standard built-in fixes (`apply-source-edits`,
  `apply-revalidated-edits`, `rewrite-node`, `apply-suggestion`,
  `remove-element`).
- Preserves `input_revision` so index refreshes reuse cached diagnostics.

### Useful `RuleSpec` and `Problem` constructors

- `RuleSpec::error(code, fix)` / `::warning(...)` / `::info(...)` / `::hint(...)`
- `.opt_in()` — marks the rule `disabled_by_default = true`
- `.exceptions("...")` / `.opt_out("...")` — populates `RuleHelp` for
  `docs/inspections.md` and MCP `shopware_explain_diagnostic`
- `.url("https://...")` — attaches a specific migration, documentation, or
  GitHub URL as the LSP `codeDescription.href` (and `- Docs:` in
  `docs/inspections.md`); when omitted, every diagnostic automatically links to
  its `### Rule \`<code>\`` anchor in `docs/inspections.md`
- `Problem::from_rule(&RULE, range, message)` or `Problem::new(code, range, message)`
- `.with_element(node_or_token)` — anchor for quick fixes when the edited node
  is wider than the squiggle range
- `.with_severity(...)`, `.with_tag(DiagnosticTag::DEPRECATED)`,
  `.with_related(...)`, `.with_removal(node, title)`
- `ProblemEditExt`: `.with_replace_node(...)`, `.with_replace_range(...)`,
  `.with_delete_node_line(...)`, `.with_suggestion(...)`, `.with_suggestions(...)`,
  `.with_edit_plan(EditPlan::new(title)...)`

---

## 2. Table-driven PHP rules with `PhpRuleSet`

`swlsp-ide-php-support` provides five data-driven PHP rules that plug directly
into a `PhpRuleSet`:

| Rule type | Matches | Automatic autofix | Reads `PhpIndex`? |
| --- | --- | --- | --- |
| `FunctionCallRule` (`FunctionCallSpec`) | Unqualified or `\global` PHP function calls (skips namespaced & method calls) | Optional `replacement: Some("new_fn")` renames callee | No |
| `SuperglobalRule` | Variable references in a static name list (`_GET`, `_POST`, …) | Diagnostic only | No |
| `MethodCallRule` (`MethodCallSpec`) | `$receiver->method(...)` where receiver is a subtype of `owner_class` | Optional `replacement: Some("newMethod")` renames method | Yes (auto-tracked) |
| `StaticCallRule` (`StaticCallSpec`) | `Class::method(...)` resolved via `use` imports | Optional `replacement: Some(("New\\Class", "newMethod"))` swaps class & method, adds `use` import, removes orphaned `use` | No |
| `AttributeStringConstantRule` (`AttributeStringConstantSpec`) | Named or positional string literal argument on a PHP attribute | `ClassConstantFix` replaces string with `Short::CONST` and adds `use` import | No |

Example combining several tables into one inspection:

```rust
use std::sync::Arc;

use swlsp_ide_php_support::diagnostics::{
    AttributeStringConstantRule, AttributeStringConstantSpec, FunctionCallRule, FunctionCallSpec,
    MethodCallRule, MethodCallSpec, PathFilter, PhpRuleSet, StaticCallRule, StaticCallSpec,
    SuperglobalRule,
};
use swlsp_language::LanguageId;
use swlsp_lsp::{Inspection, InspectionSpec, RuleSpec};
use swlsp_php::PhpIndex;

const DEBUG_FN: RuleSpec = RuleSpec::warning(
    "my_domain.php.debug_call",
    "Remove debug helpers before shipping.",
);
const SUPERGLOBAL: [RuleSpec; 1] = [RuleSpec::warning(
    "my_domain.php.superglobal",
    "Read request data from Symfony's Request object instead of PHP superglobals.",
)];
const OLD_METHOD: RuleSpec = RuleSpec::warning(
    "my_domain.php.old_method",
    "Call newRun() instead of oldRun().",
);
const OLD_STATIC: RuleSpec = RuleSpec::warning(
    "my_domain.php.old_factory",
    "Use NewFactory::make() instead of OldFactory::create().",
);
const ATTR_CONST: RuleSpec = RuleSpec::hint(
    "my_domain.php.route_scope_const",
    "Use the Scope class constant instead of a raw string.",
);

const FN_SPECS: &[FunctionCallSpec] = &[FunctionCallSpec {
    rule: DEBUG_FN,
    names: &["var_dump", "dd", "dump"],
    message: "Remove debugging call {name}() before shipping",
    replacement: None,
}];
const FN_RULES: &[RuleSpec] = &[DEBUG_FN];

const METHOD_SPECS: &[MethodCallSpec] = &[MethodCallSpec {
    rule: OLD_METHOD,
    owner_class: "App\\Service",
    method: "oldRun",
    message: "{method}() is deprecated; call newRun()",
    replacement: Some("newRun"),
}];
const METHOD_RULES: &[RuleSpec] = &[OLD_METHOD];

const STATIC_SPECS: &[StaticCallSpec] = &[StaticCallSpec {
    rule: OLD_STATIC,
    class: "App\\OldFactory",
    method: "create",
    message: "OldFactory::create() is deprecated; use NewFactory::make()",
    replacement: Some(("App\\NewFactory", "make")),
}];
const STATIC_RULES: &[RuleSpec] = &[OLD_STATIC];

const ATTR_SPECS: &[AttributeStringConstantSpec] = &[AttributeStringConstantSpec {
    rule: ATTR_CONST,
    attribute: "App\\Attribute\\MyRoute",
    parameter: "scope",
    position: 0,
    constants: &[("api", "App\\Scope", "API")],
}];
const ATTR_RULES: &[RuleSpec] = &[ATTR_CONST];

pub fn new_my_php_inspection(php_index: Option<PhpIndex>) -> Arc<dyn Inspection> {
    PhpRuleSet::new(
        InspectionSpec::new(
            "my_domain.php.checks",
            "Project PHP checks.",
            "shopware",
            &[LanguageId::Php],
            "shopware-lsp",
        ),
        php_index,
    )
    .with_path_filter(PathFilter::all().exclude_tests().exclude_vendor())
    .with_rule(FunctionCallRule::new(FN_SPECS, FN_RULES))
    .with_rule(SuperglobalRule::new(
        &SUPERGLOBAL,
        &["_GET", "_POST", "_REQUEST"],
        "Avoid PHP superglobal {name}; inject the Request instead",
    ))
    .with_rule(MethodCallRule::new(METHOD_SPECS, METHOD_RULES))
    .with_rule(StaticCallRule::new(STATIC_SPECS, STATIC_RULES))
    .with_rule(AttributeStringConstantRule::new(ATTR_SPECS, ATTR_RULES))
    .into_inspection()
}
```

What `PhpRuleSet::into_inspection()` handles for you:

- Collects every rule's `RuleSpec` into one `InspectionDefinition` (including
  inline `RuleHelp`).
- Builds one lazy `PhpRuleContext` per document: CST scans (`function_calls()`,
  `member_calls()`, `scoped_calls()`, `attributes()`, `classes()`, `methods()`,
  `variables()`, `strings()`, `object_creations()`), `NameResolver`, and
  `swlsp_lsp_phpanalysis::for_document` are computed at most once and only when
  a rule actually asks for them.
- Derives `input_revision`: `Some(0)` when every rule has
  `needs_php_index() == false`, or `inputs(&php_index)` automatically when any
  rule needs semantic types (add `.with_extra_revision(...)` if a rule also
  reads another index).
- Wires all standard built-in fixes **plus** `PhpEditFix` and `ClassConstantFix`.
- Sorts reported problems deterministically by byte span and code.

---

## 3. Custom PHP rules with `PhpRule` and `PhpEditPlan`

When a PHP rule needs custom logic beyond the static tables, implement `PhpRule`
and attach import-aware fixes using `PhpEditPlan` + `PhpSnippet`.

```rust
use swlsp_ide_php_support::diagnostics::{
    PhpEditPlan, PhpRule, PhpRuleContext, PhpSnippet, ProblemPhpEditExt,
};
use swlsp_lsp::{BoxError, Problem, RuleSpec};
use swlsp_parser_php::{query as phpquery, syntax::TK_IDENTIFIER};
use swlsp_syntax::SyntaxNodeExt;

const MISSING_VOID_RETURN: RuleSpec = RuleSpec::hint(
    "my_domain.php.missing_return_type",
    "Add the : void return type to event handler methods.",
);
const RULES: &[RuleSpec] = &[MISSING_VOID_RETURN];

pub struct MissingVoidReturnRule;

impl PhpRule for MissingVoidReturnRule {
    fn rules(&self) -> &'static [RuleSpec] {
        RULES
    }

    fn needs_php_index(&self) -> bool {
        true // calls ctx.class_is_subtype_of(...)
    }

    fn check(&self, ctx: &PhpRuleContext<'_>, out: &mut Vec<Problem>) -> Result<(), BoxError> {
        for class in ctx.classes() {
            ctx.ctx.check()?;
            if !ctx.class_is_subtype_of(class, "App\\BaseHandler")? {
                continue;
            }
            for method in phpquery::methods(class) {
                if phpquery::method_name(&method) != "handle"
                    || !phpquery::method_return_type(&method).is_empty()
                {
                    continue;
                }
                let range = method
                    .child_token_of_kind(TK_IDENTIFIER)
                    .map_or_else(|| method.range_trimmed_trivia(), |t| t.text_range());
                out.push(
                    Problem::from_rule(
                        &MISSING_VOID_RETURN,
                        range,
                        "Handler::handle() should declare a : void return type",
                    )
                    .with_element(method.clone())
                    .with_php_edit(
                        PhpEditPlan::new("Add : void return type")
                            .set_return_type(&method, PhpSnippet::raw("void")),
                    ),
                );
            }
        }
        Ok(())
    }
}
```

### `PhpRuleContext` quick reference

- **File & CST:** `source()`, `uri()`, `root`, `node_text(node)`, `namespace()`,
  `classes()`, `methods()`, `function_calls()`, `member_calls()`,
  `scoped_calls()`, `object_creations()`, `attributes()`, `variables()`,
  `strings()`
- **Name resolution (syntax-only, no `PhpIndex` needed):** `resolver()`,
  `resolve_name(raw)`, `attribute_fqcn(attr)`, `has_attribute(owner, fqcn)`,
  `global_function_name(call)`
- **Semantic types (return `needs_php_index() -> true`):** `analysis()`,
  `snapshot()`, `type_of(node)`, `is_subtype_of(expr, fqcn)`,
  `class_is_subtype_of(class, fqcn)`

### `PhpEditPlan` and `PhpSnippet` quick reference

`PhpSnippet` lets any `PhpEditPlan` operation reference fully qualified PHP
classes without manually managing `use` statements:

- `PhpSnippet::raw("void")` — literal PHP text
- `PhpSnippet::class_ref("Symfony\\Component\\HttpFoundation\\Response")` —
  inserts shortest unambiguous name and adds a `use` import (or falls back to
  `\FQCN` on alias conflict)
- `PhpSnippet::class_const("Shopware\\Storefront\\Framework\\Routing\\StorefrontRouteScope", "ID")` —
  renders `StorefrontRouteScope::ID` and imports the class
- `PhpSnippet::type_expr("?\\App\\Entity\\Order|\\App\\NullOrder")` — imports
  every namespaced class inside a nullable/union/intersection type
- `PhpSnippet::raw("#[{0}(name: 'foo')]").with_import("{0}", "Symfony\\Component\\Routing\\Attribute\\Route")` —
  arbitrary template with any number of imported placeholders

Available `PhpEditPlan` operations (all compose in one plan via
`swlsp_php_rewrite::Editor`):

- Ranges: `.replace_range(...)`, `.replace_node(...)`, `.insert(...)`, `.insert_after(...)`
- Class hierarchy & attributes: `.set_extends(...)`, `.remove_extends(...)`,
  `.add_implements(...)`, `.remove_implements(...)`, `.add_attribute(...)`
- Class members: `.insert_class_member(...)`, `.remove_class_member(...)`
- Calls & signatures: `.insert_argument(...)`, `.append_argument(...)`,
  `.remove_argument(...)`, `.insert_parameter(...)`, `.append_parameter(...)`,
  `.remove_parameter(...)`
- Native types: `.set_parameter_type(...)`, `.set_property_type(...)`,
  `.set_return_type(...)`
- Modifiers: `.clean_imports()` (removes `use` statements orphaned by the edit),
  `.not_preferred()`, `.lazy()`

> **Standalone PHP analyzer:** If you have a single `DeclaredAnalyzer` rather
> than a `PhpRuleSet` and want to bind `PhpEditPlan` or `class_constant_fix`,
> register it with `php_analyzer_inspection(MyAnalyzer::new(php_index))`
> (instead of `analyzer_inspection`).

---

## 4. Structured JS/TS and Twig/HTML rewrites (`JsEditor` and `TwigEditor`)

`swlsp-js-rewrite` and `swlsp-twig-rewrite` mirror `swlsp-php-rewrite`: each
editor validates and compiles structured CST edits against one immutable source
snapshot.

### Feeding editor edits directly into `EditPlan::from_edits` (no custom `QuickFix`)

For local edits computed during analysis, pass `editor.finish()?` straight into
`EditPlan::from_edits(title, document.source(), &edits)`:

```rust
use swlsp_ide::diagnostics::{EditPlan, ProblemEditExt};
use swlsp_twig_rewrite::TwigEditor;

let mut editor = TwigEditor::new(document.source());
editor.set_or_append_html_attribute(&start_tag, "rel", "noopener")?;
let edits = editor.finish()?;

problems.push(
    Problem::from_rule(&TARGET_BLANK_RULE, target_range, "Add rel=\"noopener\"")
        .with_element(start_tag.clone())
        .with_edit_plan(EditPlan::from_edits(
            "Add rel=\"noopener\"",
            document.source(),
            &edits,
        )),
);
```

`EditPlan::from_edits` automatically captures the exact original slice from
`source` for every replaced range so stale buffers are rejected safely.

### `JsEditor` and shared JS helpers (`swlsp-js-rewrite`)

- **Editor operations (`JsEditor::new(source)`):**
  - `remove_statement(&node)` — removes a statement or import together with its line
  - `replace_import_with_global(&import, binding, global)` — `import X from '...'` → `const X = <global>;`
  - `remove_destructured_binding(&var_decl, binding)` — removes one entry from `const { A, B } = Shopware;` or deletes the line when it was the only binding
  - `append_array_element(&array, element)` — handles empty, single-line, trailing-comma, and multiline arrays
  - `insert_object_property(&object, property_text, after_keys)` — inserts a property in canonical order with matching indentation
  - Raw edits: `replace_range`, `insert`, `delete`
- **Shared JS CST query helpers:**
  `import_source`, `default_import_binding`, `side_effect_import`,
  `identifier_mentions`, `is_binding_unused`, `member_calls_on_binding`,
  `single_expression`, `receiver_text`, `line_indent`, `text_range`

### `TwigEditor` (`swlsp-twig-rewrite`)

- **Editor operations (`TwigEditor::new(source)`):**
  - `rename_html_tag(&html_tag, new_name)` — renames opening tag and matching closing tag
  - `prefix_html_attribute(&attribute, prefix)` — prefixes attribute name (e.g. `":"` or `"@"`)
  - `add_html_attribute(&start_tag, attribute_text)` — inserts before `>` or `/>` while keeping spacing before `/>`
  - `set_or_append_html_attribute(&start_tag, attr_name, token_value)` — adds the attribute if absent or appends a space-separated token (e.g. `rel="noopener"`) without touching dynamic Twig values
  - `remove_html_attribute(&attribute)` — removes the attribute and its leading horizontal space
  - `replace_twig_filter(&filter_node, new_filter)` — e.g. `|raw` → `|sw_sanitize`
  - `remove_twig_filter(&filter_node)` — removes `|filter` while preserving the operand
  - Raw edits: `replace_range`, `insert`, `delete`

---

## 5. Cross-file fixes (`EditPlan::revalidate`) and project rules (`ProjectAnalysis`)

### Revalidating fixes that depend on other indexed files

If an edit is valid only because of state in **another** file (for example, a
PHP enum case, a DAL field, or an Admin component contract), attach
`.revalidate()` to `EditPlan`:

```rust
problem.with_edit_plan(
    EditPlan::new("Replace with 'active'")
        .replace_node(&node, "'active'")
        .revalidate(),
)
```

`.revalidate()` forces lazy resolution (`codeAction/resolve`) and re-runs the
inspection's analyzers against the live indexes before applying the edit. If
the other file changed and the diagnostic is no longer offered identically, the
fix fails with `HandleError::Stale` and the editor disables it cleanly.

### Whole-project rules (`ProjectAnalysis`)

When a diagnostic depends on facts collected across the entire workspace (such
as duplicate route names or cross-file inconsistencies), implement
`ProjectAnalysis` and register `analyzer_inspection(Project::new(...))`:

```rust
use std::collections::HashMap;
use std::sync::Arc;

use swlsp_ide::diagnostics::{Project, ProjectAnalysis, SummaryHandle, inputs};
use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionSpec, Problem, RuleSpec, TextDocument};

const DUPLICATE_KEY: RuleSpec = RuleSpec::warning(
    "my_domain.duplicate_key",
    "Give each definition a unique key.",
);

pub struct DuplicateKeyAnalysis {
    index: Option<Arc<MyIndexer>>,
}

impl ProjectAnalysis for DuplicateKeyAnalysis {
    type Summary = HashMap<String, Vec<String>>;

    const INSPECTION: InspectionSpec = InspectionSpec::new(
        "my_domain.duplicate_key",
        "Keys declared in more than one file.",
        "shopware",
        &[LanguageId::Yaml],
        "shopware-lsp",
    );
    const RULES: &'static [RuleSpec] = &[DUPLICATE_KEY];

    fn revision(&self) -> u64 {
        inputs(&self.index)
    }

    fn summarize(&self, ctx: &Context) -> Result<Self::Summary, BoxError> {
        ctx.check()?;
        // Build summary once per index revision from self.index.
        Ok(HashMap::new())
    }

    fn affected_paths(&self, summary: &SummaryHandle<'_, Self>) -> Result<Vec<String>, BoxError> {
        // Return closed files to include in workspace/diagnostic pulls, or Ok(Vec::new()).
        let _ = summary;
        Ok(Vec::new())
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
        summary: &SummaryHandle<'_, Self>,
    ) -> Result<Vec<Problem>, BoxError> {
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        let _summary = summary.get()?;
        let _ = (ctx, root);
        // Anchor problems in `document`'s live tree; unsaved edits win over index data.
        Ok(Vec::new())
    }
}
```

Override `summary_revision()` when `analyze` reads an additional index that
`summarize` does not need, so edits to that second index do not rebuild the
memoized summary.

---

## 6. Writing a custom `SimpleRewriteFix`

When built-in plans (`EditPlan`, `PhpEditPlan`, `with_removal`,
`with_suggestion`) cannot express a rewrite — for instance, multi-file edits,
lazy re-resolution of complex AST anchors, or custom validation — implement
`SimpleRewriteFix` and wrap it with `simple_fix(...)` inside a `BoundInspection`.

`SimpleRewriteFix` collapses `QuickFix` + `RewriteQuickFix` + JSON payload
deserialization into one trait:

```rust
use serde::{Deserialize, Serialize};
use swlsp_ide::inspections::{SimpleRewriteFix, simple_fix};
use swlsp_js_rewrite::JsEditor;
use swlsp_lsp::{BoxError, Context, FixContext, FixPresentation, FixResolution};
use swlsp_parser_js::syntax::JS_OBJECT;
use swlsp_rewrite::WorkspacePlan;

#[derive(Default, Serialize, Deserialize)]
struct AddOptionPayload {
    property: String,
}

struct AddOptionFix;

impl SimpleRewriteFix for AddOptionFix {
    type Payload = AddOptionPayload;

    fn id(&self) -> &'static str {
        "my-domain-add-option"
    }

    fn present(
        &self,
        _ctx: &Context,
        _fix: &FixContext,
        payload: &AddOptionPayload,
    ) -> Result<Option<FixPresentation>, BoxError> {
        if payload.property.is_empty() {
            return Ok(None);
        }
        Ok(Some(
            FixPresentation::quick_fix(format!("Add '{}' option", payload.property))
                .resolution(FixResolution::Lazy),
        ))
    }

    fn build(
        &self,
        _ctx: &Context,
        fix: &FixContext,
        payload: AddOptionPayload,
    ) -> Result<WorkspacePlan, BoxError> {
        let object = fix.resolve_ancestor(JS_OBJECT)?;
        let mut editor = JsEditor::new(fix.source());
        editor.insert_object_property(&object, &payload.property, &["name"])?;
        Ok(fix.single_document_plan(editor.finish()?))
    }
}
```

Useful `FixContext` helpers (all in `swlsp_lsp::FixContext`, plus
`FixContextPhpExt` in `swlsp_ide_php_support::inspections`):

- `fix.source()` — exact snapshot text
- `fix.resolve_anchor()` — verifies URI, version, language, kind, range, and hash
- `fix.resolve_node()` / `fix.resolve_ancestor(KIND)` — resolves anchor as a
  `SyntaxNode` (or walks up to the enclosing `KIND`)
- `fix.diagnostic_range()` — diagnostic's UTF-16 range converted back to byte `TextRange`
- `fix.single_document_plan(edits)` — versioned `WorkspacePlan` reusing the line index
- `fix.finish_builder(&builder)` — `builder.finish()?` + `single_document_plan`
- `fix.php_editor()` / `fix.finish_php_editor(&editor, clean_imports)` — PHP `Editor` + optional orphan-import cleanup

---

## 7. Path filtering and non-PHP rule sets

`swlsp_ide::diagnostics` ships language-neutral helpers for any domain:

- `is_test_path(uri)` / `is_vendor_path(uri)` — common PHP/JS test, fixture,
  `vendor/`, and `node_modules/` path checks.
- `PathFilter::all()` — chain `.exclude_tests()`, `.exclude_vendor()`,
  `.extensions(&[".js", ".ts"])`, `.require_any(&[...])`, `.exclude_any(&[...])`
  and call `.matches(&document.uri)`.
- `DocumentRule<C>`, `run_document_rules`, `rule_set_definition`,
  `sort_problems` — build composable rule sets for Twig, JavaScript, YAML,
  JSON, XML, or SCSS using the exact same pattern as `PhpRuleSet`.

---

## 8. Registration, caching, reference docs, and tests

### Checklist before opening a PR

1. **Right domain crate:** Place the analyzer and inspection in its
   `crates/ide-<domain>` crate. Domain crates must never depend on each other;
   shared language-neutral helpers go in `crates/ide`, shared PHP helpers go in
   `crates/ide-php-support`.
2. **Stable IDs and `RuleHelp`:** Diagnostic and inspection IDs are config/API
   contracts. Every diagnostic code must have non-empty `RuleHelp` (inline via
   `RuleSpec` is preferred).
3. **Complete `input_revision`:** Declare every index the analyzer reads via
   `inputs(&self.index)` (or `Some(0)` for document-only analyzers). Never leave
   out an index or disk read — that causes stale diagnostics. If you introduce a
   new index input, add coverage to
   [`crates/app/tests/workspace/tests/inspection_inputs_test.rs`](../../crates/app/tests/workspace/tests/inspection_inputs_test.rs).
4. **Update the generated reference:** Any new inspection, code, or `RuleHelp`
   text requires regenerating [`docs/inspections.md`](../inspections.md):

   ```bash
   SHOPWARE_LSP_UPDATE_REFERENCE=1 cargo test -p swlsp-app inspection_reference
   ```

   `inspection_reference_is_up_to_date` fails in CI if the file is stale or any
   code lacks `RuleHelp`.
5. **Write fixture markup tests:** Use `{|code:text|}` fixtures from
   `swlsp_ide::diagnostics::test_support` and `swlsp_ide::inspections::test_support`:

   ```rust
   use swlsp_ide::diagnostics::test_support::check_problems;
   use swlsp_ide::inspections::test_support::{
       check_diagnostics, check_fix, check_fix_all, check_only_fix,
   };

   // Analyzer-only check:
   check_problems(&NoAlertAnalyzer, uri, "{|shopware.javascript.no_alert:alert|}('hi');");

   // Full inspection check:
   check_diagnostics(inspection.as_ref(), uri, before);

   // Single-fix assertion (verifies no new parser errors are introduced):
   let presentation = check_only_fix(inspection.as_ref(), uri, before, after);
   assert!(presentation.preferred);

   // Specific fix ID when a problem offers multiple fixes:
   check_fix(inspection.as_ref(), uri, before, fix_id, after);

   // Bulk sequential preferred-fix test (mirrors check --fix and source.fixAll):
   let applied = check_fix_all(inspection.as_ref(), uri, before, after);
   assert_eq!(applied, 2);
   ```

   `check_fix`, `check_only_fix`, and `check_fix_all` automatically re-parse
   the edited document and fail if the rewrite introduces new parser errors
   (mirroring `Server::validate_workspace_plan`). Also add negative cases (what
   the rule deliberately ignores), version boundary cases when using
   `VersionResolver`, and a staleness test if you wrote a custom
   `SimpleRewriteFix`.
6. **Run full backend validation:**

   ```bash
   mise run rust-check
   ```

   (Runs formatting check, Clippy with `-D warnings`, all workspace tests
   including `inspection_reference_is_up_to_date` and `inspection_inputs_test`,
   and integration-suite compilation.)
