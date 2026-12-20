use std::collections::HashMap;

use super::*;

#[test]
fn feature_version_boundaries() {
    for definition in all() {
        assert!(supports(
            Version::new(definition.major, definition.minor, 0),
            definition.feature
        ));
        let (mut previous_major, mut previous_minor) = (definition.major, definition.minor - 1);
        if previous_minor < 0 {
            previous_major -= 1;
            previous_minor = 99;
        }
        assert!(!supports(
            Version::new(previous_major, previous_minor, 0),
            definition.feature
        ));
    }
    assert!(!supports_id(Version::new(99, 0, 0), "missing"));
    assert!(supports_id(Version::new(8, 4, 0), "property-hooks"));
}

#[test]
fn feature_ids_round_trip() {
    for feature in Feature::ALL {
        assert_eq!(Feature::from_id(feature.id()), Some(feature));
    }
    assert_eq!(
        all().first().map(|definition| definition.feature),
        Some(Feature::IndentedHeredoc)
    );
    assert_eq!(
        all().last().map(|definition| definition.feature),
        Some(Feature::ReadonlyDefaults)
    );
}

#[test]
fn unsupported_message_formats_versions() {
    assert_eq!(
        unsupported_message(&lookup(Feature::Enums), Version::new(8, 0, 3)),
        "Enums (PHP 8.1 or newer) cannot be used with the package minimum of PHP 8.0"
    );
}

#[test]
fn detect_modern_php_features() {
    let source = r#"<?php
#[Example]
class Modern {
    final public const string KIND = 'modern';
    final public private(set) string $name {
        get => $this->name;
        set(string $value) { $this->name = $value; }
    }
    public function __construct(final public readonly string $id) {}
    public function run(A&B $both, (A&B)|C $dnf): A|B {
        $value = $this?->factory(name: 'x');
        return match ($value) { null => throw new Error(), default => $value };
    }
}
enum State { case Ready; }
trait Extras { const EXTRA = 1; }
const CALLBACK = strlen(...);
class Shared { public private(set) static $key; }
#[Deprecated] const LEGACY = 1;
$anonymous = new readonly class {};
[$a, &$b] = $values;
$text = <<<LABEL
  value
  LABEL;
(void) do_work();
class Holder {
    public function copy(): static { return clone($this, ['x' => 1]); }
}
function test(mixed $input, true $yes, false $no, null $none, $x = new Example(),): never {
    static $length = strlen("text");
    $values = [...$input];
    $f = fn() => 0o77;
    $v ??= 1_000;
    try { call(1,); } catch (Exception) {}
    $value = new Example()->run() |> trim(...);
    $constant = Example::{$name};
    $callback = run(?, 1);
    $quit = exit(...);
    $copy = clone(...);
    OBJ->name = "x";
}
readonly class Defaults { public int $x = 1; }
"#;
    let parsed = swlsp_parser_php::parse(source);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let occurrences = detect(&parsed.root());
    let mut counts: HashMap<Feature, usize> = HashMap::new();
    for occurrence in &occurrences {
        *counts.entry(occurrence.feature).or_default() += 1;
        assert!(occurrence.range.end() > occurrence.range.start());
        assert!(usize::from(occurrence.range.end()) <= source.len());
    }
    for feature in Feature::ALL {
        let expected = match feature {
            // These require a resolved attribute name and have provider tests.
            Feature::OverrideProperty | Feature::OverrideConstant => continue,
            Feature::TypedProperties => 2,
            _ => 1,
        };
        assert_eq!(counts.get(&feature), Some(&expected), "{feature:?}");
    }
}

#[test]
fn detect_ignores_ordinary_declarations() {
    let parsed = swlsp_parser_php::parse(
        "<?php\nclass Legacy {\n    public const KIND = 'legacy';\n    private $name;\n    public function __construct(string $id) {}\n}",
    );
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    assert!(detect(&parsed.root()).is_empty());
}

#[test]
fn distinguishes_similar_syntax_and_ignores_comments_and_strings() {
    for (source, expected) in [
        ("foo(...$args);", None),
        ("foo(...);", Some((Feature::FirstClassCallables, "..."))),
        ("foo(1, ...);", Some((Feature::PartialApplication, "..."))),
        (
            "foo(1, /* last */);",
            Some((Feature::TrailingCallComma, ",")),
        ),
        ("foo(1,", None),
        ("(new A())->foo();", None),
        ("new A()->foo();", Some((Feature::NewDereference, "new"))),
        (
            "function f(): int|false {}",
            Some((Feature::UnionTypes, "int|false")),
        ),
        (
            "function f(): ?false {}",
            Some((Feature::StandaloneFalse, "false")),
        ),
        (
            "function f(): null|false {}",
            Some((Feature::StandaloneFalse, "null|false")),
        ),
        ("try {} catch (A|B $e) {}", None),
        ("// $a ??= 1_000;\n echo 'foo(...) |> bar';", None),
        ("$a = [&$b];", None),
    ] {
        let source = format!("<?php {source}");
        let parsed = swlsp_parser_php::parse(&source);
        let found: Vec<_> = detect(&parsed.root())
            .into_iter()
            .map(|o| {
                (
                    o.feature,
                    &source[usize::from(o.range.start())..usize::from(o.range.end())],
                )
            })
            .collect();
        assert_eq!(found, expected.into_iter().collect::<Vec<_>>(), "{source}");
    }
}

#[test]
fn initializer_and_property_context_set_the_minimum() {
    for (code, minor) in [
        ("function f($x = [new A()]) {}", 1),
        ("#[Map(new A())] class C {}", 1),
        ("function f() { static $x = [new A()]; }", 1),
        ("function f() { static $x = 1 + strlen('abc'); }", 3),
        ("function f() { static $x = [foo()]; }", 3),
        ("function f($input) { static $x = $input; }", 3),
        ("const F = strlen(...);", 5),
        ("class C { const F = [A::run(...)]; }", 5),
        ("function f($name = strlen(...)) {}", 5),
        ("class C { public private(set) static string $x; }", 5),
        ("class C { public private(set) string $x; }", 4),
        ("$f = strlen(...);", 1),
        ("$f = bar(?, ?, ...);", 6),
    ] {
        let source = format!("<?php {code}");
        let parsed = swlsp_parser_php::parse(&source);
        assert!(parsed.errors.is_empty(), "{code}: {:?}", parsed.errors);
        let features = detect(&parsed.root());
        let unsupported = |version| {
            features
                .iter()
                .filter(|item| !supports(Version::new(8, version, 0), item.feature))
                .count()
        };
        assert_eq!(unsupported(minor - 1), 1, "{code}: {features:?}");
        assert_eq!(unsupported(minor), 0, "{code}: {features:?}");
    }
}

#[test]
fn nested_function_bodies_and_constant_static_values_are_not_dynamic_initializers() {
    let tree = swlsp_parser_php::parse(
        r#"<?php
        function f() {
            static $values = [1 + 2, Foo::BAR];
            static $factory = fn() => new A();
            static $callback = function () { return strlen(...); };
        }
    "#,
    );
    assert!(tree.errors.is_empty());
    let features = detect(&tree.root())
        .into_iter()
        .map(|o| o.feature)
        .collect::<Vec<_>>();
    assert_eq!(
        features,
        [
            Feature::DynamicStaticInitializers,
            Feature::ArrowFunctions,
            Feature::DynamicStaticInitializers,
            Feature::FirstClassCallables
        ]
    );
}
