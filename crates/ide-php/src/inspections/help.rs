//! What to do about the core PHP diagnostics; see [`swlsp_lsp::RuleHelp`].
//!
//! The PHP analysis reports only what it is sure of: a value of unknown or
//! mixed type, or a class with a matching magic method, is never the
//! subject of a finding.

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
        url: "",
    }
}

pub(crate) const PHP: &[RuleHelp] = &[
    help(
        "php.unusedImport",
        "Remove the import; a quick fix removes that item, and the Organize Imports source \
         action cleans up the whole file.",
        "A name used only in a doc comment counts as used. Files with a syntax error are \
         not checked.",
        "",
    ),
    help(
        "php.uselessVariable",
        "Return the assigned expression directly. The quick fix removes the temporary variable and \
         keeps the expression in place.",
        "Only adjacent statements inside functions, methods and closures are checked. Shared \
         variables, reference returns, annotated assignments and variables read in a surrounding \
         finally block are left alone.",
        "Keep a descriptive temporary by adding a comment above the assignment or \
         disable diagnostics.rules.php.uselessVariable.",
    ),
    help(
        "php.abstract",
        "Use Implement missing methods and replace the throwing stubs, implement the methods manually, or declare the class abstract.",
        "Abstract classes, interfaces and traits are not checked; a method inherited from a \
         parent or a trait counts.",
        "",
    ),
    help(
        "php.arguments",
        "Pass the arguments the signature in the message expects: the detail after the \
         colon names the parameter and the type given.",
        "Arguments of unknown or mixed type match anything. Extra positional arguments to a \
         function declared in the project are accepted, as PHP does. Calls with a spread of \
         unknown shape and dynamic callees are not checked. A partial application is checked \
         like a call: a `?` stands for an argument of any type, `...` for all that are \
         left, and more placeholders than parameters are an error.",
        "",
    ),
    help(
        "php.deprecated",
        "Use the replacement the message or the declaration's @deprecated note names.",
        "Uses inside a declaration that is itself deprecated, and inside the deprecated \
         class itself, are not reported.",
        "",
    ),
    help(
        "php.duplicate",
        "Keep one declaration of the class: rename or remove the other, or correct the \
         namespace so it matches the file's PSR-4 path.",
        "",
        "",
    ),
    help(
        "php.enumValue",
        "Use a declared backing value in from(). Use tryFrom() and handle null if invalid input is expected.",
        "Only checks literal arguments when every case has a known backing value of the same type. Skips dynamic values and tryFrom().",
        "Suppress php.enumValue when deliberately testing ValueError.",
    ),
    help(
        "php.matchMissing",
        "Handle the listed enum cases or add a default arm. The quick fix adds throwing arms for you to fill in.",
        "Skips subjects without a unique enum type, dynamic conditions and matches with a default arm.",
        "Suppress php.matchMissing if the unhandled cases should throw.",
    ),
    help(
        "php.matchImpossible",
        "Choose a condition of the same type as the subject. PHP match uses strict comparisons.",
        "Skips comparisons whose types may overlap, including unknown types and unions.",
        "Suppress php.matchImpossible if you are deliberately testing an impossible comparison.",
    ),
    help(
        "php.matchDuplicate",
        "Remove the repeated condition. The quick fix removes an entire arm only when its sole condition is duplicated and no comments would be lost.",
        "Checks only known literals and resolved enum cases.",
        "Suppress php.matchDuplicate if you need to keep the repeated condition.",
    ),
    help(
        "php.extension",
        "If the runtime has the extension, add it to php.extensions (or remove it from \
         php.disabledExtensions) in .config/shopware-lsp.yaml; otherwise stop using the symbol.",
        "Reported only for an extension the project explicitly lacks; an extension whose \
         availability is unknown is not reported.",
        "",
    ),
    help(
        "php.inheritance",
        "Do not extend the class: use composition, or decorate its service. A class marked \
         @final in its PHPDoc is not meant to be extended and may become final.",
        "",
        "",
    ),
    help(
        "php.override",
        "Make the member compatible with the one it overrides: same static-ness, no \
         narrower visibility, compatible parameter and return types. For a method marked \
         #[Override] that overrides nothing, correct its name or remove the attribute.",
        "Constructors, private parent members and interfaces are not checked. With \
         #[\\ReturnTypeWillChange] the return type is not compared.",
        "",
    ),
    help(
        "php.phpunitDataProvider",
        "Point the test at an existing public provider. For PHPUnit 10 and newer declare the provider static and remove any use of $this.",
        "Dynamic names and ambiguous targets are skipped. Legacy annotations require static methods only when the project declares PHPUnit 10 or newer.",
        "Suppress an intentional exception with @noinspection php.phpunitDataProvider.",
    ),
    help(
        "php.parse",
        "Correct the syntax at the reported position; the message names what the parser \
         expected.",
        "",
        "",
    ),
    help(
        "php.redundantOverride",
        "Use the Remove redundant override quick fix to inherit the parent implementation. \
         This includes empty methods over empty parents, copied bodies and exact calls to \
         the parent that preserve the result.",
        "Requires a unique concrete parent method and matching native signatures. Skips \
         possible trait substitutions, default arguments, comments, attributes other than \
         #[Override] and copied code with scope-dependent names or unresolved members.",
        "Document why the override is intentional or disable diagnostics.rules.php.redundantOverride.",
    ),
    help(
        "php.returnType",
        "Return a value of the declared type, or change the declared return type.",
        "Generators are not checked, nor are values of unknown or mixed type or declared \
         types with unresolved templates.",
        "",
    ),
    help(
        "php.undefined",
        "Correct the name, import the class with a use statement, or declare the member. \
         A class with one close match has a quick fix that corrects the name or its import. A \
         class that exists in another namespace has a quick fix that imports it, for up to ten \
         classes of that name. For a class of an optional package, guard the use with class_exists().",
        "Functions and constants are never reported. Not reported: members on a receiver of \
         unknown type, on classes with a matching magic method (__call, __get, ...), on \
         stdClass and #[AllowDynamicProperties] classes, and static:: on a class that is not \
         final.",
        "Guard an optional class with class_exists(), interface_exists(), trait_exists() or \
         enum_exists(), and an optional method with method_exists(); guarded uses are not \
         reported.",
    ),
    help(
        "php.version",
        "Use syntax supported by the minimum PHP version in the nearest composer.json. \
         The check uses require.php first, then the PHP minimum for the required Shopware \
         package (shopware/core, platform, administration, or storefront), then \
         config.platform.php.",
        "Packages without a known minimum are skipped. Only syntax is checked.",
        "Use @noinspection PhpVersionInspection for an intentional exception.",
    ),
    help(
        "php.visibility",
        "Use a public method or accessor of the class, or widen the member's visibility if \
         the class is yours.",
        "Not reported for classes with a matching magic method, and for Closure::bind \
         scopes.",
        "",
    ),
];
