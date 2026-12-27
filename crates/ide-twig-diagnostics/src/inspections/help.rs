//! What to do about the Twig markup diagnostics; see
//! [`swlsp_lsp::RuleHelp`].

use swlsp_lsp::RuleHelp;

const fn help(
    code: &'static str,
    fix: &'static str,
    exceptions: &'static str,
    opt_out: &'static str,
) -> RuleHelp {
    RuleHelp {
        code,
        fix,
        exceptions,
        opt_out,
    }
}

pub(crate) const MARKUP: &[RuleHelp] = &[
    help(
        "twig.raw.attribute",
        "Remove |raw so Twig escapes the value, or use |escape('html_attr') for a value \
         that is not quoted. For JSON in an attribute use |json_encode without raw.",
        "raw in element content is not reported.",
        "",
    ),
    help(
        "twig.sanitize.attribute",
        "Remove |sw_sanitize so Twig escapes the value; to drop markup from the text use \
         |striptags.",
        "sw_sanitize in element content is not reported.",
        "",
    ),
    help(
        "twig.raw.translation",
        "Replace |raw with |sw_sanitize: it keeps the allowed formatting of the snippet and \
         removes scripts.",
        "json_encode|raw and raw on a plain variable are not reported.",
        "",
    ),
    help(
        "twig.html.target_blank",
        "Add rel=\"noopener\" to the link (rel=\"noopener noreferrer\" to also hide the referrer).",
        "A rel or target built with Twig is not judged.",
        "",
    ),
    help(
        "twig.html.button_type",
        "Add type=\"button\" for a button that runs a script, type=\"submit\" for one that \
         submits its form.",
        "A tag with Twig between its attributes is not judged; it may add the type.",
        "",
    ),
    help(
        "twig.html.img_alt",
        "Add alt text that says what the image shows, from a snippet; use alt=\"\" for a \
         decorative image.",
        "A tag with Twig between its attributes is not judged.",
        "",
    ),
    help(
        "twig.html.duplicate_attribute",
        "Remove one of the two; browsers ignore the second. Merge class values into one \
         attribute.",
        "Attributes in different branches of an if are not duplicates.",
        "",
    ),
];

pub(crate) const TWIG: &[RuleHelp] = &[
    help(
        "twig.include.missing",
        "Pass the required input in the variables map. The quick fix can forward a compatible variable of the same name.",
        "Only isolated calls to a single template with a types tag are checked. Calls with dynamic maps and known globals are skipped.",
        "Mark an optional input with ? after its name in the types tag.",
    ),
    help(
        "twig.include.typo",
        "Check the argument name against the target's types tag. The quick fix corrects a likely typo and preserves the value.",
        "Only an unambiguous one-edit match is reported. Templates can accept additional inputs.",
        "Declare the additional input in the target if the spelling is intentional.",
    ),
    help(
        "twig.include.type",
        "Pass a value compatible with the declared input type. A quick fix removes quotes from simple boolean and integer literals.",
        "Unknown types and unions with a compatible alternative are skipped.",
        "Use a union in the types tag if the template accepts several types.",
    ),
    help(
        "twig.template.missing",
        "Correct the template name, or create the template; quick fixes offer close names \
         and, for a name below templates/, create the file.",
        "Skips computed names, includes marked `ignore missing` and response views in app scripts outside scanned directories.",
        "Add `ignore missing` to an include whose template is optional.",
    ),
    help(
        "twig.template.abstract",
        "Render a template that extends the abstract one, or remove the \
         {# @twigstan-abstract #} comment when the template is meant to be rendered.",
        "Only PHP render calls are checked; extending, including and embedding an abstract \
         template is allowed.",
        "",
    ),
    help(
        "twig.template.block.missing",
        "Use a block the template or one of its parents defines; a quick fix offers close names.",
        "Only renderBlock() and renderBlockView() on a controller are checked.",
        "",
    ),
    help(
        "twig.component.missing",
        "Use the name of a registered Twig component; a quick fix offers close names.",
        "",
        "",
    ),
    help(
        "twig.component.prop.missing",
        "Pass the missing prop. The quick fix can forward a compatible variable of the same name.",
        "Checks Twig props without defaults and required PHP mount parameters. Dynamic prop maps and inputs provided by the embedded template context are skipped.",
        "Give an optional prop a default value in the props tag or mount signature.",
    ),
    help(
        "twig.component.prop.type",
        "Pass a value matching the declared type. Use a colon before a bound HTML prop or remove quotes around a boolean or integer in a prop map.",
        "Only clearly incompatible values are reported. Unknown types and complex bound HTML expressions are skipped.",
        "If the component accepts more types, reflect them in the prop annotation or PHP declaration.",
    ),
    help(
        "twig.component.prop.typo",
        "Check the suggested spelling and rename the prop if appropriate.",
        "Only a unique close match to an unsupplied prop is reported. Common HTML attributes and data-* and aria-* keys are ignored.",
        "Pass an intentional extra attribute in the attributes map.",
    ),
    help(
        "twig.component.block.missing",
        "Use a block the component's template defines; a quick fix offers close names.",
        "",
        "",
    ),
    help(
        "twig.component.live_action.missing",
        "Use an action the live component declares with #[LiveAction]; a quick fix offers \
         close names.",
        "",
        "",
    ),
    help(
        "twig.component.live_argument.missing",
        "Use a parameter name of the live action; a quick fix offers close names.",
        "",
        "",
    ),
    help(
        "twig.component.mixed_syntax",
        "Inside <twig:Component> write <twig:block name=\"...\"> in place of {% block %}.",
        "{% block %} inside the {% component %} tag syntax is valid and not reported.",
        "",
    ),
    help(
        "twig.component.self_macro_import",
        "Import the macros by the template's full path; _self refers to the component's \
         template inside a component.",
        "",
        "",
    ),
    help(
        "twig.component.live_event.missing",
        "Emit an event a #[LiveListener] listens to, or add the listener; a quick fix \
         offers close names.",
        "",
        "",
    ),
    help(
        "twig.component.live_event_argument.missing",
        "Use an argument the listener declares with #[LiveArg]; a quick fix offers close names.",
        "",
        "",
    ),
    help(
        "twig.filter.deprecated",
        "Use the replacement the deprecation message names.",
        "",
        "",
    ),
    help(
        "twig.function.deprecated",
        "Use the replacement the deprecation message names.",
        "",
        "",
    ),
    help(
        "twig.tag.deprecated",
        "Use the replacement the deprecation message names.",
        "",
        "",
    ),
    help(
        "twig.test.deprecated",
        "Use the replacement the deprecation message names.",
        "",
        "",
    ),
    help(
        "twig.enum.missing",
        "Pass the fully qualified name of an existing PHP enum; a quick fix offers close names.",
        "",
        "",
    ),
    help(
        "twig.enum.invalid",
        "Pass an enum: enum() and enum_cases() do not accept other classes. For a class \
         constant use constant().",
        "",
        "",
    ),
    help(
        "twig.macro.missing",
        "Use a macro the imported template defines; a quick fix offers close names.",
        "Calls through a namespace that resolves to no template are not checked.",
        "",
    ),
    help(
        "twig.member.null",
        "Rule null out before the access: wrap it in {% if value %}, use the null-safe \
         accessor (value?.member, Twig 3.23), or give a fallback with ?? or |default.",
        "Off by default: Twig yields null for an attribute of null unless strict_variables \
         is on. Accesses inside `is defined`, the left side of ??, the input of |default \
         and a ?. chain are not reported; neither are values of unknown type.",
        "Leave the rule disabled when the project does not run with strict_variables.",
    ),
    help(
        "twig.variable.undefined",
        "Pass the variable from the render call or the including template, assign it with \
         {% set %}, or declare an optional one with {% types { name?: 'type' } %} and test \
         it with `is defined`.",
        "Off by default. Reported only when a PHP render call passes variables to the \
         template or to one that includes or extends it. Variables added at render time by \
         event listeners or extensions are not seen; templates rendered with a context held \
         in a variable, and templates used by too many others, are not checked.",
        "Declare a variable the analysis cannot see with {# @var name type #} or \
         {% types { name: 'type' } %}.",
    ),
    help(
        "twig.type.dumped",
        "Remove the {% dump_type %} tag once the type is clear; Twig itself does not know \
         the tag.",
        "Takes a variable or an attribute path (product.name); without an argument it \
         lists the variables known at that position.",
        "",
    ),
    help(
        "twig.member.missing",
        "Use a property or method the PHP class has (Twig also tries getX(), isX() and \
         hasX()), or correct the declared type of the variable.",
        "Checks definite object types and likely typos in indexed Shopware translated fields. Other arrays, values of \
         unknown type, ArrayAccess and Traversable objects, stdClass and classes with __get \
         or __call are not checked; neither is a member a known subclass of the type has, \
         nor any member when a known subclass has array or magic access.",
        "",
    ),
    help(
        "twig.member.deprecated",
        "Use the replacement named in the PHP declaration. In app scripts, the quick fix moves deprecated `EntitySearchResult` reads such as `ids`, `count` and `get(id)` through `entities` when both methods accept the arguments. Writes and calls that return a new search result require manual review.",
        "",
        "",
    ),
    help(
        "twig.member.arguments",
        "Pass the arguments the PHP method expects; the message names the mismatch.",
        "Arguments of unknown type match anything. Calls with named or spread arguments, \
         and classes with __call, are not checked.",
        "",
    ),
    help(
        "twig.member.not-callable",
        "Drop the parentheses to read the property, or call a method that exists: with \
         parentheses Twig only calls methods.",
        "",
        "",
    ),
    help(
        "frontend.snippet.missing",
        "Correct the key, create a Storefront snippet in Resources/snippet/**/*.json, \
         or add the key to an existing Symfony messages catalogue. The same finding \
         offers the available quick fixes.",
        "A key in either catalogue counts. This rule covers the messages domain in \
         Storefront templates and other Twig templates in projects with Storefront \
         snippets. Other translation domains use the Symfony rules. Keys built at \
         runtime are skipped.",
        "",
    ),
    help(
        "admin.snippet.missing",
        "Add the key to an Administration snippet file of the extension; the quick fix \
         \"Create admin snippet\" does it. Or correct the key.",
        "Keys built at runtime are not checked, nor are module titles and descriptions that \
         contain spaces (plain text).",
        "",
    ),
];
