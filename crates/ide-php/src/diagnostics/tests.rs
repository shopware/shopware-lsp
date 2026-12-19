use super::*;
use swlsp_ide::diagnostics::test_support::check_problems;
use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_php::PhpIndex;

const URI: &str = "file:///project/Child.php";

fn check(fixture: &str) {
    let cache = tempfile::tempdir().unwrap();
    let index = PhpIndex::open(cache.path(), None).unwrap();
    let analyzer = PhpSemanticAnalyzer(Arc::new(PhpFeatures::new(Some(index.clone()))));
    check_problems(&analyzer, URI, fixture);
    index.close().unwrap();
}

#[test]
fn redundant_override_compares_implementations_and_exact_calls() {
    check(
        r"<?php
class Base {
    protected int $count;
    public function hook(): void {}
    public function value(int $x): int { return $x + 1; }
    public function get(): int { return $this->count; }
    protected function save(int $a, int $b): void {}
    public static function make(string $name): string { return $name; }
}
class Middle extends Base {}
class Child extends Middle {
    public function {|php.redundantOverride:hook|}(): void {  }
    public function {|php.redundantOverride:value|}(int $x): int { return $x+1; }
    public function {|php.redundantOverride:get|}(): int { return $this->count; }
    protected function {|php.redundantOverride:save|}(int $a, int $b): void {
        parent::save($a, $b);
    }
    public static function {|php.redundantOverride:make|}(string $name): string {
        return parent::make($name);
    }
}",
    );
}

#[test]
fn redundant_override_keeps_changes_in_behavior_and_contract() {
    check(
        r"<?php
abstract class Base {
    abstract public function required(): void;
    private function local(): void {}
    protected function wider(): void {}
    public function fixed(): void {}
    public function optional(int $x = 1): void {}
    public function named(int $x): void {}
    public function hook(): void { echo 1; }
    public function save(int $a, int $b): void {}
    public function run(): void {}
    public function value(int $x): int { return $x + 1; }
    public function discard() { return 1; }
    public function here(): string { return __CLASS__; }
    public function intentional(): void {}
    public function annotated(): void {}
}
class Child extends Base {
    public function required(): void {}
    public function local(): void {}
    public function wider(): void {}
    final public function fixed(): void {}
    public function optional(int $x = 2): void {}
    public function named(int $y): void {}
    public function hook(): void {}
    public function save(int $a, int $b): void { parent::save($b, $a); }
    public function run(): void { parent::run(); echo 2; }
    public function value(int $x): int { return parent::value($x + 1); }
    public function discard() { parent::discard(); }
    public function here(): string { return __CLASS__; }
    public function intentional(): void { /* deliberately blank */ }
    /** Public API */
    public function annotated(): void {}
}",
    );
}

#[test]
fn redundant_override_checks_the_nearest_implementation_and_trait_dispatch() {
    check(
        r"<?php
class Base {
    private int $value;
    public function get(): int { return $this->value; }
    public function hook(): void {}
}
class Middle extends Base {
    private int $value;
    public function get(): int { return $this->value; }
    public function hook(): void { echo 1; }
}
class Child extends Middle {
    public function hook(): void {}
}
trait Hooks { public function hook(): void { echo 2; } }
class Other extends Base {
    use Hooks;
    public function hook(): void { parent::hook(); }
}",
    );
}

#[test]
fn redundant_override_uses_the_live_child_and_current_index_across_restarts() {
    let cache = tempfile::tempdir().unwrap();
    let path = "/project/Base.php";
    let index = PhpIndex::open(cache.path(), None).unwrap();
    index
        .index(&ParsedFile::new(
            path,
            br"<?php
namespace Vendor;
class Context {}
class Base {
    public function value(): int { return 42; }
    public function install(Context $ctx): void {}
}"
            .to_vec(),
        ))
        .unwrap();
    index.close().unwrap();

    let index = PhpIndex::open(cache.path(), None).unwrap();
    let analyzer = PhpSemanticAnalyzer(Arc::new(PhpFeatures::new(Some(index.clone()))));
    let fixture = r"<?php
use Vendor\Base as ParentClass;
use Vendor\Context;
class Child extends ParentClass {
    public function {|php.redundantOverride:value|}(): int { return 42; }
    public function {|php.redundantOverride:install|}(Context $ctx): void { parent::install($ctx); }
}";
    let (document, _) = check_problems(&analyzer, URI, fixture);
    index
        .index(&ParsedFile::new(
            path,
            br"<?php
namespace Vendor;
class Context {}
class Base {
    public function value(): int { return 43; }
    public function install(Context $ctx): void {}
}"
            .to_vec(),
        ))
        .unwrap();
    check_problems(
        &analyzer,
        URI,
        &fixture.replace("{|php.redundantOverride:value|}", "value"),
    );
    index.removed_files(&[path.to_owned()]).unwrap();
    let problems = analyzer
        .0
        .analyze(&swlsp_lsp::Context::background(), &document)
        .unwrap();
    assert!(
        !problems
            .iter()
            .any(|p| p.id.as_str() == "php.redundantOverride")
    );
    index.close().unwrap();
}

#[test]
fn redundant_override_respects_forwarding_forms_and_method_metadata() {
    check(
        r"<?php
class Keep {}
class Base {
    public function hook() {}
    public function output(string ...$names): void {}
    public function other(): void {}
    public function byName(int $value): int { return $value; }
    public function wrong(): void {}
    public function label(): string { return 'a b'; }
    public function ignored(): int { return 123; }
    public function kept(): int { return 123; }
    public function identity(): self { return $this; }
}
class Child extends Base {
    #[\Override]
    public function {|php.redundantOverride:hook|}() { parent::hook(); }
    public function {|php.redundantOverride:output|}(string ...$names): void { parent::output(...$names); }
    public function {|php.redundantOverride:byName|}(int $value): int { return parent::byName(value: $value); }
    public function wrong(): void { parent::other(); }
    public function label(): string { return 'ab'; }
    public function ignored(): int { return 123; } // @phpstan-ignore-line
    #[Keep]
    public function kept(): int { return 123; }
    public function identity(): self { return $this; }
}",
    );
}
