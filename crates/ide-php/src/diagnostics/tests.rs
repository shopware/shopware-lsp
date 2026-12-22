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

#[test]
fn redundant_override_removal_keeps_neighbors_and_rejects_stale_matches() {
    use swlsp_ide::inspections::test_support::{
        check_diagnostics, check_fix, fix_context, quick_fix_with_id,
    };
    use swlsp_lsp::{Context, FixResolution, REMOVE_ELEMENT_FIX_ID, TextDocument};
    use swlsp_rewrite::HandleError;

    let cache = tempfile::tempdir().unwrap();
    let index = PhpIndex::open(cache.path(), None).unwrap();
    let parent = |value| {
        let source =
            format!("<?php class Base {{ public function value(): int {{ return {value}; }} }}");
        index
            .index(&ParsedFile::new("/project/Base.php", source.into_bytes()))
            .unwrap();
    };
    parent(42);
    let inspection = semantic_inspection(Arc::new(PhpFeatures::new(Some(index.clone()))));
    let fixture = "<?php\r\nclass Child extends Base {\r\n    #[\\Override]\r\n    public function {|php.redundantOverride:value|}(): int { return 42; }\r\n\r\n    /** Keep */\r\n    public function other(): int { return 1; }\r\n}";
    let expected = "<?php\r\nclass Child extends Base {\r\n    /** Keep */\r\n    public function other(): int { return 1; }\r\n}";
    let action = check_fix(
        inspection.as_ref(),
        URI,
        fixture,
        REMOVE_ELEMENT_FIX_ID,
        expected,
    );
    assert_eq!(action.title, "Remove redundant override");
    assert_eq!(action.resolution, FixResolution::Lazy);
    assert!(action.preferred);
    check_diagnostics(inspection.as_ref(), URI, expected);

    let (document, problems) = check_diagnostics(inspection.as_ref(), URI, fixture);
    let problem = &problems[0];
    let mut fix = fix_context(&document, problem, &problem.fixes[0], None);
    let registered = quick_fix_with_id(inspection.as_ref(), REMOVE_ELEMENT_FIX_ID);
    let stale = |fix: &swlsp_lsp::FixContext| {
        let error = registered
            .as_rewrite()
            .unwrap()
            .build(&Context::background(), fix)
            .unwrap_err();
        assert!(
            error
                .downcast_ref::<HandleError>()
                .is_some_and(HandleError::is_stale)
        );
    };
    parent(43);
    stale(&fix);
    parent(42);
    fix.document = Arc::new(TextDocument::new(URI, document.source(), 2));
    stale(&fix);
    index.close().unwrap();
}

#[test]
fn implement_methods() {
    let cache = tempfile::tempdir().unwrap();
    let index = PhpIndex::open(cache.path(), None).unwrap();
    let inspection = semantic_inspection(Arc::new(PhpFeatures::new(Some(index.clone()))));
    let prefix = r"<?php
namespace App;
use Vendor\Item as Product;
interface Contract { public static function &load(self $from, ?Product &$item = null, string ...$ids): Product; }
class Child implements Contract";
    crate::inspections::test_support::check_fix(
        inspection.as_ref(),
        URI,
        &format!(
            "{} {{}}",
            prefix.replace("class Child", "class {|php.abstract:Child|}")
        ),
        implement_methods::ID,
        r"<?php
namespace App;
use Vendor\Item as Product;
use LogicException;
interface Contract { public static function &load(self $from, ?Product &$item = null, string ...$ids): Product; }
class Child implements Contract {
    public static function &load(Contract $from, ?Product &$item = null, string ...$ids): Product
    {
        throw new LogicException('Not implemented.');
    }
}",
    );
    index.close().unwrap();
}

#[test]
fn implement_methods_groups_inherited_requirements_and_skips_trait_implementations() {
    use crate::inspections::test_support::{check_diagnostics, check_fix, document, inspect};
    let cache = tempfile::tempdir().unwrap();
    let index = PhpIndex::open(cache.path(), None).unwrap();
    let inspection = semantic_inspection(Arc::new(PhpFeatures::new(Some(index.clone()))));
    let prefix = r"<?php
interface A { function done(): void; function run(array $options = []): void; }
interface B extends A {}
interface C { function run(array $options = []): void; }
trait Ready { public function done(): void {} }
abstract class Base { abstract protected function count(int $size = 10): int; }
";
    let expected = format!(
        r"{prefix}class Child extends Base implements B, C {{
    use Ready;
    protected function count(int $size = 10): int
    {{
        throw new LogicException('Not implemented.');
    }}

    public function run(array $options = []): void
    {{
        throw new LogicException('Not implemented.');
    }}
}}"
    );
    // Every `php.abstract` problem on the class binds the fix so per-diagnostic
    // code-action requests work regardless of which problem is selected.
    let before = format!("{prefix}class Child extends Base implements B, C {{\n    use Ready;\n}}");
    let problems = inspect(inspection.as_ref(), &document(URI, &before));
    let abstract_problems: Vec<_> = problems
        .iter()
        .filter(|p| p.id.as_str() == "php.abstract")
        .collect();
    assert_eq!(abstract_problems.len(), 2);
    assert!(abstract_problems.iter().all(|p| {
        p.fixes
            .iter()
            .any(|fix| fix.id.as_str() == implement_methods::ID)
    }));

    let action = check_fix(
        inspection.as_ref(),
        URI,
        &format!(
            "{prefix}class {{|php.abstract:Child|}} extends Base implements B, C {{\n    use Ready;\n}}"
        ),
        implement_methods::ID,
        &expected,
    );
    assert_eq!(action.title, "Implement missing methods");
    assert_eq!(action.resolution, swlsp_lsp::FixResolution::Lazy);
    check_diagnostics(inspection.as_ref(), URI, &expected);
    index.close().unwrap();
}

#[test]
fn implement_methods_supports_covariance_widening_and_skips_bad_methods_individually() {
    use crate::inspections::test_support::{check_diagnostics, check_fix};
    let cache = tempfile::tempdir().unwrap();
    let index = PhpIndex::open(cache.path(), None).unwrap();
    let inspection = semantic_inspection(Arc::new(PhpFeatures::new(Some(index.clone()))));
    let prefix = r"<?php
class Entity {}
class Product extends Entity {}
interface BaseContract { function fetch(): Entity; function widen(): void; function conflict(): int; function badDefault($x = SOME_CONST): void; }
interface SubContract extends BaseContract { function fetch(): Product; }
interface OtherContract { function conflict(): string; }
abstract class AbstractParent { abstract protected function widen(): void; }
";
    let expected = format!(
        r"{prefix}class Child extends AbstractParent implements SubContract, OtherContract {{
    public function fetch(): Product
    {{
        throw new LogicException('Not implemented.');
    }}

    public function widen(): void
    {{
        throw new LogicException('Not implemented.');
    }}
}}"
    );
    check_fix(
        inspection.as_ref(),
        URI,
        &format!(
            "{prefix}class {{|php.abstract:Child|}} extends AbstractParent implements SubContract, OtherContract {{}}"
        ),
        implement_methods::ID,
        &expected,
    );
    // Conflicting and non-literal-default methods remain reported after valid ones are generated.
    let (_, remaining) = check_diagnostics(
        inspection.as_ref(),
        URI,
        &expected.replace(
            "class Child",
            "class {|php.abstract:{|php.abstract:Child|}|}",
        ),
    );
    assert_eq!(remaining.len(), 2);
    index.close().unwrap();
}

#[test]
fn implement_methods_present_does_not_read_external_files_from_disk() {
    use crate::inspections::test_support::{
        apply_single, document, fix_context, inspect, quick_fix_with_id,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use swlsp_lsp::{BoxError, Context, DocumentResolver, DocumentSnapshot};

    struct SpyResolver {
        uri: String,
        snapshot: DocumentSnapshot,
        reads: Arc<AtomicUsize>,
    }
    impl DocumentResolver for SpyResolver {
        fn resolve_document(
            &self,
            _ctx: &Context,
            uri: &str,
        ) -> Result<DocumentSnapshot, BoxError> {
            assert_eq!(uri, self.uri);
            self.reads.fetch_add(1, Ordering::Relaxed);
            Ok(self.snapshot.clone())
        }
    }

    let cache = tempfile::tempdir().unwrap();
    let index = PhpIndex::open(cache.path(), None).unwrap();
    let contract_source = "<?php interface A { function load(int $limit = 10): void; }";
    index
        .index(&ParsedFile::new(
            "/project/A.php",
            contract_source.as_bytes().to_vec(),
        ))
        .unwrap();
    let inspection = semantic_inspection(Arc::new(PhpFeatures::new(Some(index.clone()))));
    let doc = document(URI, "<?php class Child implements A {}");
    let problems = inspect(inspection.as_ref(), &doc);
    let problem = problems
        .iter()
        .find(|p| p.id.as_str() == "php.abstract")
        .unwrap();
    let reads = Arc::new(AtomicUsize::new(0));
    let contract_uri = swlsp_uriutil::file_uri("/project/A.php");
    let resolver: Arc<dyn DocumentResolver> = Arc::new(SpyResolver {
        uri: contract_uri.clone(),
        snapshot: DocumentSnapshot {
            document: Arc::new(TextDocument::new(&contract_uri, contract_source, 0)),
            version: None,
        },
        reads: reads.clone(),
    });
    let context = fix_context(&doc, problem, &problem.fixes[0], Some(resolver));
    let fix = quick_fix_with_id(inspection.as_ref(), implement_methods::ID);

    assert!(
        fix.present(&Context::background(), &context)
            .unwrap()
            .is_some()
    );
    assert_eq!(reads.load(Ordering::Relaxed), 0);

    let updated = apply_single(&fix, &context);
    assert_eq!(reads.load(Ordering::Relaxed), 1);
    assert!(updated.contains("public function load(int $limit = 10): void"));
    index.close().unwrap();
}

#[test]
fn implement_methods_rejects_conflicts_and_context_dependent_defaults() {
    use crate::inspections::test_support::{document, fix_context, inspect, quick_fix_with_id};
    let cache = tempfile::tempdir().unwrap();
    let index = PhpIndex::open(cache.path(), None).unwrap();
    let inspection = semantic_inspection(Arc::new(PhpFeatures::new(Some(index.clone()))));
    let fix = quick_fix_with_id(inspection.as_ref(), implement_methods::ID);
    for source in [
        "<?php interface A {function run(): int;} interface B {function run(): string;} class Test implements A,B {}",
        "<?php interface A {function run($x = SOME_CONSTANT);} class Test implements A {}",
        "<?php interface A {function run();} class Test implements A {",
    ] {
        let doc = document(URI, source);
        let problems = inspect(inspection.as_ref(), &doc);
        let problem = problems
            .iter()
            .find(|p| p.id.as_str() == "php.abstract")
            .unwrap();
        let context = fix_context(&doc, problem, &problem.fixes[0], None);
        assert!(
            fix.present(&swlsp_lsp::Context::background(), &context)
                .unwrap()
                .is_none(),
            "{source}"
        );
    }
    index.close().unwrap();
}

#[test]
fn implement_methods_rechecks_index_and_document_version() {
    use crate::inspections::test_support::{
        check_diagnostics, check_fix, fix_context, quick_fix_with_id,
    };
    let cache = tempfile::tempdir().unwrap();
    let index = PhpIndex::open(cache.path(), None).unwrap();
    let contract = |body: &str| {
        index
            .index(&ParsedFile::new(
                "/project/A.php",
                format!("<?php interface A {{ {body} }}").into_bytes(),
            ))
            .unwrap()
    };
    contract("function run(): void;");
    let inspection = semantic_inspection(Arc::new(PhpFeatures::new(Some(index.clone()))));
    let fixture = "<?php /* 😀 */ class {|php.abstract:Test|} implements A {}";
    check_fix(
        inspection.as_ref(),
        URI,
        fixture,
        implement_methods::ID,
        "<?php /* 😀 */ class Test implements A {\n    public function run(): void\n    {\n        throw new LogicException('Not implemented.');\n    }\n}",
    );
    let (doc, problems) = check_diagnostics(inspection.as_ref(), URI, fixture);
    let mut context = fix_context(&doc, &problems[0], &problems[0].fixes[0], None);
    let fix = quick_fix_with_id(inspection.as_ref(), implement_methods::ID);
    let rewrite = fix.as_rewrite().unwrap();
    let ctx = swlsp_lsp::Context::background();
    contract("");
    assert!(rewrite.build(&ctx, &context).is_err());
    contract("function run(): void;");
    context.document = Arc::new(TextDocument::new(URI, doc.source(), 2));
    assert!(
        rewrite
            .build(&ctx, &context)
            .unwrap_err()
            .downcast_ref::<swlsp_rewrite::HandleError>()
            .is_some_and(swlsp_rewrite::HandleError::is_stale)
    );
    index.close().unwrap();
}

#[test]
fn implement_methods_preserves_crlf_and_omits_doc_only_types() {
    let cache = tempfile::tempdir().unwrap();
    let index = PhpIndex::open(cache.path(), None).unwrap();
    let inspection = semantic_inspection(Arc::new(PhpFeatures::new(Some(index.clone()))));
    let prefix = "<?php\r\ninterface A { /** @return int */ function value($item); }\r\n";
    crate::inspections::test_support::check_fix(
        inspection.as_ref(),
        URI,
        &format!("{prefix}enum {{|php.abstract:State|}} implements A {{}}"),
        implement_methods::ID,
        &format!(
            "{prefix}enum State implements A {{\r\n    public function value($item)\r\n    {{\r\n        throw new LogicException('Not implemented.');\r\n    }}\r\n}}"
        ),
    );
    index.close().unwrap();
}

#[test]
fn phpunit_data_provider_visibility_and_static_contracts() {
    check(
        r"<?php
namespace PHPUnit\Framework { abstract class TestCase {} }
namespace PHPUnit\Framework\Attributes { class DataProvider {} }
namespace Tests {
    use PHPUnit\Framework\Attributes\DataProvider as Cases;
    class Demo extends \PHPUnit\Framework\TestCase {
        public function instance() {}
        private static function hidden() {}
        public static function valid() {}
        #[Cases('{|php.phpunitDataProvider:missing|}')]
        #[Cases(methodName: '{|php.phpunitDataProvider:instance|}')]
        #[Cases('{|php.phpunitDataProvider:hidden|}')]
        #[Cases('valid')]
        public function testExample() {}
        /** @dataProvider instance */
        public function testLegacy() {}
    }
}",
    );
}

#[test]
fn phpunit_annotation_requires_static_only_from_ten() {
    for (version, expected) in [
        ("9.6.0", "cases"),
        ("10.0.0", "{|php.phpunitDataProvider:cases|}"),
    ] {
        let project = tempfile::tempdir().unwrap();
        std::fs::write(project.path().join("composer.json"), "{}").unwrap();
        std::fs::write(
            project.path().join("composer.lock"),
            format!(r#"{{"packages-dev":[{{"name":"phpunit/phpunit","version":"{version}"}}]}}"#),
        )
        .unwrap();
        let cache = tempfile::tempdir().unwrap();
        let index = PhpIndex::open(cache.path(), None).unwrap();
        index.configure_project(project.path()).unwrap();
        let analyzer = PhpSemanticAnalyzer(Arc::new(PhpFeatures::new(Some(index.clone()))));
        check_problems(
            &analyzer,
            URI,
            &format!(
                r"<?php
namespace PHPUnit\Framework;
abstract class TestCase {{}}
class Test extends TestCase {{
    public function cases() {{}}
    /** @dataProvider {expected} */
    function testIt() {{}}
}}"
            ),
        );
        index.close().unwrap();
    }
}

#[test]
fn phpunit_data_provider_suppression_and_mock_visibility() {
    check(
        r"<?php
namespace PHPUnit\Framework { abstract class TestCase {} }
namespace PHPUnit\Framework\MockObject { interface MockObject { public function method(string $name): void; } }
namespace PHPUnit\Framework\Attributes { class DataProvider {} }
namespace Tests {
    use PHPUnit\Framework\Attributes\DataProvider;
    use PHPUnit\Framework\MockObject\MockObject;
    class Subject {
        public function pub(): void {}
        protected function prot(): void {}
        private function priv(): void {}
    }
    class Demo extends \PHPUnit\Framework\TestCase {
        public function instance(): array { return []; }

        /** @noinspection php.phpunitDataProvider */
        #[DataProvider('instance')]
        public function testSuppressedAttribute(): void {}

        /**
         * @noinspection php.phpunitDataProvider
         * @dataProvider missing
         */
        public function testSuppressedAnnotation(): void {}

        public function testMockVisibility(Subject&MockObject $mock): void {
            $mock->method('pub');
            $mock->method('prot');
            $mock->method('{|php.visibility:priv|}');
        }
    }
}",
    );
}

#[test]
fn match_conditions_and_enum_values() {
    check(
        r"<?php
enum State: string { case Ready = 'ready'; case Off = 'off'; }
function test(State $s, int $i) {
    $a = match ({|php.matchMissing:$s|}) {
        State::Ready => 1,
        {|php.matchDuplicate:State::Ready|} => 2,
    };
    $b = match ($i) { {|php.matchImpossible:'1'|} => 1, {|php.matchImpossible:1.0|} => 0, 1 => 2, default => 0 };
    State::from({|php.enumValue:'other'|});
    State::from('ready');
    State::tryFrom('other');
}",
    );
}

#[test]
fn match_skips_unknown_conditions_open_types_and_probes() {
    check(
        r"<?php
enum Status: int { case A = 1; case B = 2; }
function test(Status $s, mixed $other, int $i, Status|string $open) {
    $a = match ($s) { Status::A => 1, default => 0 };
    $b = match ($s) { Status::A, Status::B => 1 };
    $c = match ($s) { $other => 1 };
    $d = match ($open) { Status::A => 1 };
    $e = match ($other) { '1' => 1, 1 => 0 };
    $f = match ($i) { 1, 2 => 0, {|php.matchDuplicate:1|}, 3 => 2 };
    Status::from(2);
    Status::from({|php.enumValue:3|});
    Status::from($i);
    Status::tryFrom(3);
}",
    );
}

#[test]
fn match_fixes_follow_indexed_enums_across_restart_and_reject_stale_edits() {
    use crate::inspections::test_support::{
        check_diagnostics, check_fix, fix_context, quick_fix_with_id,
    };
    use swlsp_lsp_phpsemantic::{ADD_ARMS, REMOVE_ARM};
    let cache = tempfile::tempdir().unwrap();
    let path = "/project/Status.php";
    let index = PhpIndex::open(cache.path(), None).unwrap();
    index
        .index(&ParsedFile::new(
            path,
            br"<?php namespace Vendor; enum Status: string { case A = 'a'; case B = 'b'; }"
                .to_vec(),
        ))
        .unwrap();
    index.close().unwrap();
    let index = PhpIndex::open(cache.path(), None).unwrap();
    let features = Arc::new(PhpFeatures::new(Some(index.clone())));
    let inspection = semantic_inspection(features);
    let fixture = r"<?php
use Vendor\Status as S;
function run(S $s) {
    return match ({|php.matchMissing:$s|}) {
        S::A => 1
    };
}";
    let expected = r"<?php
use Vendor\Status as S;
function run(S $s) {
    return match ($s) {
        S::A => 1,
        \Vendor\Status::B => throw new \UnhandledMatchError(),
    };
}";
    let action = check_fix(inspection.as_ref(), URI, fixture, ADD_ARMS, expected);
    assert_eq!(action.title, "Add missing match arms");
    check_diagnostics(inspection.as_ref(), URI, expected);
    check_fix(
        inspection.as_ref(),
        URI,
        &fixture.replace('\n', "\r\n"),
        ADD_ARMS,
        &expected.replace('\n', "\r\n"),
    );
    check_diagnostics(
        inspection.as_ref(),
        URI,
        r"<?php use Vendor\Status as S; S::from({|php.enumValue:'c'|});",
    );
    let duplicate = "<?php function f(int $i) { return match ($i) { 1 => 1, {|php.matchDuplicate:1|} => 2, default => 0 }; }";
    let removed = "<?php function f(int $i) { return match ($i) { 1 => 1, default => 0 }; }";
    let action = check_fix(inspection.as_ref(), URI, duplicate, REMOVE_ARM, removed);
    assert_eq!(action.title, "Remove duplicate match arm");
    check_diagnostics(inspection.as_ref(), URI, removed);
    let (doc, problems) = check_diagnostics(inspection.as_ref(), URI, fixture);
    let mut context = fix_context(&doc, &problems[0], &problems[0].fixes[0], None);
    let registered = quick_fix_with_id(inspection.as_ref(), ADD_ARMS);
    let fix = registered.as_rewrite().unwrap();
    assert!(!fix.supports_fix_all());
    let ctx = swlsp_lsp::Context::background();
    index
        .index(&ParsedFile::new(
            path,
            br"<?php namespace Vendor; enum Status: string { case A = 'a'; case C = 'c'; }"
                .to_vec(),
        ))
        .unwrap();
    assert!(fix.build(&ctx, &context).is_err());
    check_diagnostics(
        inspection.as_ref(),
        URI,
        r"<?php use Vendor\Status as S; S::from('c');",
    );
    context.document = Arc::new(TextDocument::new(URI, doc.source(), 2));
    assert!(
        fix.build(&ctx, &context)
            .unwrap_err()
            .downcast_ref::<swlsp_rewrite::HandleError>()
            .is_some_and(swlsp_rewrite::HandleError::is_stale)
    );
    index.close().unwrap();
}

#[test]
fn match_keeps_comments_grouped_conditions_and_generators() {
    use crate::inspections::test_support::check_diagnostics;
    let cache = tempfile::tempdir().unwrap();
    let index = PhpIndex::open(cache.path(), None).unwrap();
    let inspection = semantic_inspection(Arc::new(PhpFeatures::new(Some(index.clone()))));
    let (_, problems) = check_diagnostics(
        inspection.as_ref(),
        URI,
        r"<?php
function run(int $i) {
    return match ($i) {
        1 => 0,
        {|php.matchDuplicate:1|} => 1 /* keep */,
        {|php.matchDuplicate:1|}, 2 => 2,
        {|php.matchDuplicate:2|} => (yield 3),
        default => 4,
    };
}",
    );
    assert!(problems.iter().all(|p| p.fixes.is_empty()));
    index.close().unwrap();
}

#[test]
fn match_and_enum_diagnostics_leave_unproven_values_alone() {
    check(
        r#"<?php
enum Mode: string { case A = 'one'; case B = 't'.'wo'; }
enum Side { case Left; case Right; }
enum Other { case Left; }
class Factory { public static function from(string $s) {} }
function run(Side $s, string $input) {
    Mode::from('two');
    Mode::from("$input");
    Factory::from('missing');
    $a = match ($s) { {|php.matchImpossible:Other::Left|} => 0, Side::Left => 1, default => 2 };
    $b = match (Side::Left) { Side::Left => 1 };
    $c = match (true) { {|php.matchImpossible:false|} => 1, default => 2 };
    $d = match ($s) { Side::Left => 1 }; // @phpstan-ignore-line
}"#,
    );
}

#[test]
fn match_and_enum_edge_cases_named_args_empty_match_and_phpstan_suppressions() {
    use crate::inspections::test_support::{check_diagnostics, check_fix};
    use swlsp_lsp_phpsemantic::ADD_ARMS;

    check(
        r#"<?php
enum OrderState: string { case Pending = 'p'; case Paid = 'a'; case Cancelled = 'c'; }
function run(OrderState $s, int $i, bool $b) {
    OrderState::from(value: {|php.enumValue:'bad'|});
    {|php.arguments:OrderState::from(wrong: 'bad')|};
    $a = match ($b) { \true => 1, {|php.matchDuplicate:true|} => 2, \false => 3 };
    $c = match ($i) { -9223372036854775808 => 1, default => 0 };
    // @phpstan-ignore match.unhandled
    $d = match ($s) { OrderState::Pending => 1 };
    // @phpstan-ignore match.alwaysFalse
    $e = match ($i) { '1' => 1, default => 0 };
}"#,
    );

    let cache = tempfile::tempdir().unwrap();
    let index = PhpIndex::open(cache.path(), None).unwrap();
    let inspection = semantic_inspection(Arc::new(PhpFeatures::new(Some(index.clone()))));

    // Preserves enum declaration order (Pending, Paid, Cancelled) and formats single-line empty match.
    let empty_single = r"<?php
enum OrderState { case Pending; case Paid; case Cancelled; }
function run(OrderState $s) { return match ({|php.matchMissing:$s|}) {}; }";
    let expected_single = r"<?php
enum OrderState { case Pending; case Paid; case Cancelled; }
function run(OrderState $s) { return match ($s) { \OrderState::Pending => throw new \UnhandledMatchError(), \OrderState::Paid => throw new \UnhandledMatchError(), \OrderState::Cancelled => throw new \UnhandledMatchError(), }; }";
    check_fix(
        inspection.as_ref(),
        URI,
        empty_single,
        ADD_ARMS,
        expected_single,
    );

    // Declines quick fix on an empty match containing a comment inside braces.
    let (_, problems) = check_diagnostics(
        inspection.as_ref(),
        URI,
        r"<?php
enum OrderState { case Pending; }
function run(OrderState $s) {
    return match ({|php.matchMissing:$s|}) { // todo
    };
}",
    );
    assert_eq!(problems.len(), 1);
    assert!(problems[0].fixes.is_empty());
    index.close().unwrap();
}
