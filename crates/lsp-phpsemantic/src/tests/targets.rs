use super::*;
use crate::{Declaration, TypeDefinition};
use swlsp_lsp::LocationProvider;

fn request_at(doc: &Arc<TextDocument>, offset: u32) -> DefinitionRequest {
    let pos = position(doc, offset);
    DefinitionRequest {
        params: protocol::DefinitionParams {
            text_document: identifier(doc),
            position: pos,
        },
        syntax: SyntaxContext::new(doc.clone(), pos.line, pos.character),
    }
}

fn request(doc: &Arc<TextDocument>, needle: &str) -> DefinitionRequest {
    let offset = doc.source().find(needle).unwrap() as u32 + 1;
    request_at(doc, offset)
}

#[test]
fn object_targets_follow_aliases_and_skip_non_objects() {
    let (dir, index) = open_index();
    let path = dir.path().join("Types.php");
    let types = "<?php namespace Model; class A {} class B {}";
    write(&path, types);
    index_file(&index, &path, types);
    let doc = document(
        &dir.path().join("Use.php"),
        r#"<?php
namespace App;
use Model\A as Alias;
use Model\B;
function build(): Alias|B|null { return null; }
function run(Alias|B|null $arg, int $count) {
    echo $arg;
    echo $count;
    $local = new Alias();
    echo $local;
    return build();
}"#,
        1,
    );
    let provider = Arc::new(Provider::new(Some(index)));
    let target = TypeDefinition(provider.clone());
    let model = document(&path, types, 1);
    for (needle, expected) in [
        ("$arg;", vec!["A", "B"]),
        ("$local;", vec!["A"]),
        ("build();", vec!["A", "B"]),
        ("$count;", vec![]),
    ] {
        let found = target.locations(&ctx(), &request(&doc, needle));
        assert_eq!(
            found
                .iter()
                .map(|l| {
                    assert_eq!(l.uri, model.uri);
                    source_range(&model, l.range)
                })
                .collect::<Vec<_>>(),
            expected,
            "{needle}"
        );
    }
    let binding = provider.get_definition(&ctx(), &request(&doc, "$arg;"));
    assert_eq!(binding[0].range.start.line, 5);
}

#[test]
fn method_targets_include_all_contracts_once() {
    let (dir, index) = open_index();
    let doc = document(
        &dir.path().join("Contracts.php"),
        r#"<?php
interface A { public function run(): void; }
interface B extends A { public function run(): void; }
abstract class Base implements A { abstract public function run(): void; }
class Child extends Base implements B {
    public function run(): void {}
    public function other(): void {}
}
function callIt(Child $obj) { $obj->run(); $obj->other(); }
"#,
        1,
    );
    let target = Declaration(Arc::new(Provider::new(Some(index))));
    for (needle, expected) in [
        ("run(): void {}", vec![1, 2, 3]),
        ("run();", vec![1, 2, 3]),
        ("other();", vec![6]),
    ] {
        let found = target.locations(&ctx(), &request(&doc, needle));
        assert_eq!(
            found.iter().map(|l| l.range.start.line).collect::<Vec<_>>(),
            expected,
            "{needle}"
        );
    }
}

#[test]
fn receiver_contracts_and_fallbacks_are_independent_for_union_arms() {
    let (dir, index) = open_index();
    let doc = document(
        &dir.path().join("Union.php"),
        r#"<?php
interface Factory { public function make(): void; }
class Base { public function make(): void {} }
class Child extends Base implements Factory {}
class Other { public function make(): void {} }
function callIt(Child|Other $obj) { $obj->make(); }
"#,
        1,
    );
    let target = Declaration(Arc::new(Provider::new(Some(index))));
    let found = target.locations(&ctx(), &request(&doc, "make();"));
    assert_eq!(
        found.iter().map(|l| l.range.start.line).collect::<Vec<_>>(),
        [1, 4]
    );
}

#[test]
fn scoped_call_distinguishes_class_name_and_return_type() {
    let (dir, index) = open_index();
    let doc = document(
        &dir.path().join("Scoped.php"),
        r#"<?php
class Item {}
class Factory {
    public const VERSION = '1.0';
    public static Item $item;
    public static function make(): Item { return new Item(); }
}
Factory::make();
Factory::$item;
Factory::VERSION;
Factory::class;
"#,
        1,
    );
    let target = TypeDefinition(Arc::new(Provider::new(Some(index))));
    for (needle, line) in [
        ("Factory::make();", 2),
        ("make();", 1),
        ("Factory::$item;", 2),
        ("$item;", 1),
        ("Factory::VERSION;", 2),
        ("Factory::class;", 2),
    ] {
        let found = target.locations(&ctx(), &request(&doc, needle));
        assert_eq!(
            found.iter().map(|l| l.range.start.line).collect::<Vec<_>>(),
            [line],
            "{needle}"
        );
    }
    // Cursor at the exact end of the receiver (`Factory|::...`) still targets `Factory`.
    for needle in ["Factory::make();", "Factory::$item;", "Factory::class;"] {
        let offset = doc.source().find(needle).unwrap() as u32 + "Factory".len() as u32;
        let found = target.locations(&ctx(), &request_at(&doc, offset));
        assert_eq!(
            found.iter().map(|l| l.range.start.line).collect::<Vec<_>>(),
            [2],
            "end of receiver in {needle}"
        );
    }
}

#[test]
fn flow_narrowing_and_end_of_variable_receiver_resolve_narrowed_type() {
    let (dir, index) = open_index();
    let doc = document(
        &dir.path().join("Flow.php"),
        r#"<?php
class Other {}
class A { public function other(): Other { return new Other(); } }
class B { public function other(): Other { return new Other(); } }
function run(A|B $arg): void {
    if ($arg instanceof A) {
        $arg->other();
    }
}
"#,
        1,
    );
    let target = TypeDefinition(Arc::new(Provider::new(Some(index))));
    let call_start = doc.source().find("$arg->other()").unwrap() as u32;
    // Both inside `$arg` and immediately before `->` (`$arg|->other()`), keep the narrowed type `A`.
    for offset in [call_start + 1, call_start + "$arg".len() as u32] {
        let found = target.locations(&ctx(), &request_at(&doc, offset));
        assert_eq!(
            found.iter().map(|l| l.range.start.line).collect::<Vec<_>>(),
            [2],
            "offset {offset}"
        );
    }
    let found = target.locations(&ctx(), &request(&doc, "other();"));
    assert_eq!(
        found.iter().map(|l| l.range.start.line).collect::<Vec<_>>(),
        [1]
    );
}

#[test]
fn special_types_resolve_to_owning_and_parent_classes() {
    let (dir, index) = open_index();
    let doc = document(
        &dir.path().join("Special.php"),
        r#"<?php
class Base {}
class Child extends Base {
    public ?self $next = null;
    public function up(parent $p): static {
        return $this;
    }
}
"#,
        1,
    );
    let target = TypeDefinition(Arc::new(Provider::new(Some(index))));
    for (needle, line) in [("$next", 2), ("$p)", 1), ("up(", 2), ("$this;", 2)] {
        let found = target.locations(&ctx(), &request(&doc, needle));
        assert_eq!(
            found.iter().map(|l| l.range.start.line).collect::<Vec<_>>(),
            [line],
            "{needle}"
        );
    }
}

#[test]
fn declaration_falls_back_when_only_internal_interface_matches_and_dedups_shared_contracts() {
    let (dir, index) = open_index();
    index.configure_project(dir.path()).unwrap();
    let doc = document(
        &dir.path().join("Internal.php"),
        r#"<?php
class Counter implements \Countable {
    public function count(): int { return 0; }
}
interface Shared { public function run(): void; }
class One implements Shared { public function run(): void {} }
class Two implements Shared { public function run(): void {} }
function go(Counter $c, One|Two $u): void {
    $c->count();
    $u->run();
}
"#,
        1,
    );
    let target = Declaration(Arc::new(Provider::new(Some(index))));
    // `\Countable::count` is internal, so declaration falls back to `Counter::count`.
    for needle in ["count(): int", "count();"] {
        let found = target.locations(&ctx(), &request(&doc, needle));
        assert_eq!(
            found.iter().map(|l| l.range.start.line).collect::<Vec<_>>(),
            [2],
            "{needle}"
        );
    }
    // Both `One` and `Two` implement `Shared`; `Shared::run` is returned once with no concrete fallback.
    let found = target.locations(&ctx(), &request(&doc, "run();"));
    assert_eq!(
        found.iter().map(|l| l.range.start.line).collect::<Vec<_>>(),
        [4]
    );
}
