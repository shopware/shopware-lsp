use super::*;
use swlsp_lsp::{CallHierarchyCallsRequest, CallHierarchyPrepareRequest, CallHierarchyProvider};

fn prepare(
    provider: &Provider,
    doc: &Arc<TextDocument>,
    needle: &str,
) -> CallHierarchyCallsRequest {
    let at = doc.source().find(needle).unwrap() as u32 + 1;
    let items = provider
        .prepare_call_hierarchy(
            &ctx(),
            &CallHierarchyPrepareRequest {
                params: protocol::CallHierarchyPrepareParams {
                    text_document: identifier(doc),
                    position: position(doc, at),
                },
                syntax: syntax(doc, at),
            },
        )
        .unwrap();
    assert_eq!(items.len(), 1, "{needle}");
    CallHierarchyCallsRequest {
        item: items[0].clone(),
        documents: vec![doc.clone()],
    }
}

#[test]
fn groups_real_calls_by_identity_across_files() {
    let (dir, index) = open_index();
    let path = dir.path().join("Lib.php");
    let lib = r#"<?php namespace Lib;
class A { public function run() {} }
class B { public function run() {} }
function helper() {}
"#;
    write(&path, lib);
    index_file(&index, &path, lib);
    let file = dir.path().join("Use.php");
    let source = r#"<?php
use Lib\A as Service;
use function Lib\helper as work;
function entry(Service $a, Lib\B $b) {
    /* 🦀 */ $a->run();
    if (true) { $a->run(); }
    $b->run();
    work();
    $read = $a->run;
    $callable = $a->run(...);
    $f = fn() => $a->run();
    $g = function () use ($a) { $a->run(); };
}
"#;
    write(&file, source);
    index_file(&index, &file, source);
    let provider = Provider::new(Some(index));
    let doc = document(&file, source, 1);
    let request = prepare(&provider, &doc, "entry(");
    let outgoing = provider.outgoing_calls(&ctx(), &request).unwrap();
    assert_eq!(outgoing.len(), 3, "{outgoing:#?}");
    let target = prepare(&provider, &doc, "run();");
    let a = outgoing.iter().find(|c| c.to == target.item).unwrap();
    assert_eq!(
        a.from_ranges
            .iter()
            .map(|r| r.start.line)
            .collect::<Vec<_>>(),
        [4, 5]
    );
    assert_eq!(source_range(&doc, a.from_ranges[0]), "run");
    let mut target = target;
    target.documents.clear();
    let incoming = provider.incoming_calls(&ctx(), &target).unwrap();
    assert_eq!(incoming.len(), 1, "{incoming:#?}");
    assert_eq!(incoming[0].from, request.item);
    assert_eq!(incoming[0].from_ranges, a.from_ranges);
    let helper = prepare(&provider, &doc, "work();");
    assert_eq!(helper.item.name, "helper");
    assert_eq!(
        provider.incoming_calls(&ctx(), &helper).unwrap()[0]
            .from_ranges
            .len(),
        1
    );
}

#[test]
fn unsaved_changes_replace_indexed_calls_and_invalidate_removed_items() {
    let (dir, index) = open_index();
    let path = dir.path().join("Live.php");
    let source = "<?php function target() {} function caller() { target(); }";
    write(&path, source);
    index_file(&index, &path, source);
    let provider = Provider::new(Some(index));
    let doc = document(&path, source, 1);
    let mut request = prepare(&provider, &doc, "target()");
    let mut caller = prepare(&provider, &doc, "caller()");
    let edit = document(
        &path,
        "<?php\nfunction target() {}\nfunction caller() {}\nfunction added() { target(); }",
        2,
    );
    request.documents = vec![edit.clone()];
    caller.documents = vec![edit];
    let incoming = provider.incoming_calls(&ctx(), &request).unwrap();
    assert_eq!(incoming.len(), 1);
    assert_eq!(incoming[0].from.name, "added");
    assert_eq!(incoming[0].from_ranges[0].start.line, 3);
    assert!(provider.outgoing_calls(&ctx(), &caller).unwrap().is_empty());
    request.documents = vec![document(&path, "<?php function replacement() {}", 3)];
    assert!(
        provider
            .incoming_calls(&ctx(), &request)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn inherited_static_calls_recursion_cancellation_and_removal() {
    let (dir, index) = open_index();
    let path = dir.path().join("Static.php");
    let source = r#"<?php
class Base { public static function start() { self::start(); } }
class Child extends Base {}
function run() { Child::start(); Child::start(...); }
"#;
    write(&path, source);
    index_file(&index, &path, source);
    let provider = Provider::new(Some(index.clone()));
    let doc = document(&path, source, 1);
    let mut request = prepare(&provider, &doc, "start() {");
    let incoming = provider.incoming_calls(&ctx(), &request).unwrap();
    assert_eq!(incoming.len(), 2, "{incoming:#?}");
    assert!(incoming.iter().all(|call| call.from_ranges.len() == 1));
    let outgoing = provider.outgoing_calls(&ctx(), &request).unwrap();
    assert_eq!(outgoing[0].to, request.item);
    let token = CancellationToken::new();
    token.cancel();
    let cancelled = Context::with_token(token);
    assert!(is_cancellation(
        provider
            .incoming_calls(&cancelled, &request)
            .unwrap_err()
            .as_ref()
    ));
    assert!(is_cancellation(
        provider
            .outgoing_calls(&cancelled, &request)
            .unwrap_err()
            .as_ref()
    ));
    request.documents.clear();
    std::fs::remove_file(&path).unwrap();
    assert!(
        provider
            .incoming_calls(&ctx(), &request)
            .unwrap()
            .is_empty()
    );
    assert!(
        provider
            .outgoing_calls(&ctx(), &request)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn instantiation_follows_inherited_constructors_but_stops_at_overrides() {
    let (dir, index) = open_index();
    let path = dir.path().join("Construct.php");
    let source = r#"<?php
class Base { public function __construct() {} }
class Child extends Base {}
class Other extends Child { public function __construct() {} }
function make(Child $arg) { new Child(); new Other(); echo Child::class; }
"#;
    write(&path, source);
    index_file(&index, &path, source);
    let provider = Provider::new(Some(index));
    let doc = document(&path, source, 1);
    let mut target = prepare(&provider, &doc, "Child();");
    assert_eq!(target.item.name, "__construct");
    assert_eq!(target.item.selection_range.start.line, 1);
    let outgoing = provider
        .outgoing_calls(&ctx(), &prepare(&provider, &doc, "make("))
        .unwrap();
    assert_eq!(outgoing.len(), 2, "{outgoing:#?}");
    for _ in 0..2 {
        let incoming = provider.incoming_calls(&ctx(), &target).unwrap();
        assert_eq!(incoming.len(), 1, "{incoming:#?}");
        assert_eq!(incoming[0].from_ranges.len(), 1);
        assert_eq!(source_range(&doc, incoming[0].from_ranges[0]), "Child");
        target.documents.clear();
    }
}

#[test]
fn cross_file_calls_follow_open_target_positions_and_reject_foreign_items() {
    let (dir, index) = open_index();
    let path = dir.path().join("Target.php");
    let source = "<?php function target() {}";
    write(&path, source);
    index_file(&index, &path, source);
    let provider = Provider::new(Some(index));
    let caller = document(
        &dir.path().join("Caller.php"),
        "<?php function caller() { target(); }",
        1,
    );
    let mut request = prepare(&provider, &caller, "caller()");
    request
        .documents
        .push(document(&path, "<?php\n\nfunction target() {}", 2));
    let outgoing = provider.outgoing_calls(&ctx(), &request).unwrap();
    assert_eq!(outgoing.len(), 1);
    assert_eq!(outgoing[0].to.selection_range.start.line, 2);
    request.documents.pop();
    request
        .documents
        .push(document(&path, "<?php function replacement() {}", 3));
    assert!(
        provider
            .outgoing_calls(&ctx(), &request)
            .unwrap()
            .is_empty()
    );
    request.item.data = Some(serde_json::json!({"domain":"admin"}));
    assert!(
        provider
            .incoming_calls(&ctx(), &request)
            .unwrap()
            .is_empty()
    );
    assert!(
        provider
            .outgoing_calls(&ctx(), &request)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn class_alias_constructors_comments_and_incomplete_calls() {
    let (dir, index) = open_index();
    let path = dir.path().join("Alias.php");
    let source = r#"<?php
class Base { public function __construct() {} }
class_alias(Base::class, LegacyBase::class);
class SubLegacy extends LegacyBase {}
function make(Base $arg) {
    new LegacyBase();
    new SubLegacy();
    new /* comment */ Base();
    new // comment
        Base();
    Base::();
    echo Base::class;
}
"#;
    write(&path, source);
    index_file(&index, &path, source);
    let provider = Provider::new(Some(index));
    let doc = document(&path, source, 1);

    let mut target = prepare(&provider, &doc, "LegacyBase();");
    assert_eq!(target.item.name, "__construct");
    assert_eq!(target.item.selection_range.start.line, 1);

    let outgoing = provider
        .outgoing_calls(&ctx(), &prepare(&provider, &doc, "make("))
        .unwrap();
    assert_eq!(outgoing.len(), 1, "{outgoing:#?}");
    assert_eq!(outgoing[0].to, target.item);
    assert_eq!(
        outgoing[0]
            .from_ranges
            .iter()
            .map(|r| r.start.line)
            .collect::<Vec<_>>(),
        [5, 6, 7, 9]
    );

    // Check both open-buffer and disk-backed (pre-filtered) incoming calls.
    for _ in 0..2 {
        let incoming = provider.incoming_calls(&ctx(), &target).unwrap();
        assert_eq!(incoming.len(), 1, "{incoming:#?}");
        assert_eq!(incoming[0].from.name, "make");
        assert_eq!(incoming[0].from_ranges, outgoing[0].from_ranges);
        target.documents.clear();
    }
}

#[test]
fn ignores_attribute_args_and_property_hooks_and_formats_anonymous_class_detail() {
    let (dir, index) = open_index();
    let path = dir.path().join("Scopes.php");
    let source = r#"<?php
class Helper { public function __construct() {} }
function helper() {}
#[MyAttr(new Helper())]
class Demo {
    #[MyAttr(new Helper())]
    public function __construct(
        public string $name {
            get { return helper(); }
        }
    ) {}
}
function factory() {
    return new class {
        public function work() {
            helper();
        }
    };
}
"#;
    write(&path, source);
    index_file(&index, &path, source);
    let provider = Provider::new(Some(index));
    let doc = document(&path, source, 1);

    let ctor = prepare(&provider, &doc, "__construct() {}");
    assert!(provider.incoming_calls(&ctx(), &ctor).unwrap().is_empty());

    let demo_ctor = prepare(&provider, &doc, "__construct(\n");
    assert!(
        provider
            .outgoing_calls(&ctx(), &demo_ctor)
            .unwrap()
            .is_empty()
    );

    let mut helper = prepare(&provider, &doc, "helper() {}");
    for _ in 0..2 {
        let incoming = provider.incoming_calls(&ctx(), &helper).unwrap();
        assert_eq!(incoming.len(), 1, "{incoming:#?}");
        assert_eq!(incoming[0].from.name, "work");
        assert_eq!(incoming[0].from.detail, "{anonymous}::work");
        let outgoing = provider
            .outgoing_calls(
                &ctx(),
                &CallHierarchyCallsRequest {
                    item: incoming[0].from.clone(),
                    documents: helper.documents.clone(),
                },
            )
            .unwrap();
        assert_eq!(outgoing.len(), 1, "{outgoing:#?}");
        assert_eq!(outgoing[0].to, helper.item);
        helper.documents.clear();
    }
}

#[test]
fn handles_lossy_utf8_files_uncleaned_uris_and_nullsafe_calls() {
    let (dir, index) = open_index();
    let path = dir.path().join("Latin1.php");
    let mut raw = b"<?php // caf\xe9\n".to_vec();
    raw.extend_from_slice(
        b"class Svc { public function run() {} }\nfunction caller(?Svc $s) { $s?->run(); }\n",
    );
    std::fs::write(&path, &raw).unwrap();
    let source = String::from_utf8_lossy(&raw).into_owned();
    index_file(&index, &path, &source);
    let provider = Provider::new(Some(index));
    let doc = document(&path, &source, 1);

    let mut target = prepare(&provider, &doc, "run() {}");
    target.documents.clear();
    // Simulate a client returning an uncleaned URI with repeated slashes.
    target.item.uri = target.item.uri.replace("/Latin1.php", "//Latin1.php");

    let incoming = provider.incoming_calls(&ctx(), &target).unwrap();
    assert_eq!(incoming.len(), 1, "{incoming:#?}");
    assert_eq!(incoming[0].from.name, "caller");
    assert_eq!(incoming[0].from_ranges[0].start.line, 2);

    let outgoing = provider
        .outgoing_calls(
            &ctx(),
            &CallHierarchyCallsRequest {
                item: incoming[0].from.clone(),
                documents: Vec::new(),
            },
        )
        .unwrap();
    assert_eq!(outgoing.len(), 1, "{outgoing:#?}");
    assert_eq!(outgoing[0].to.name, "run");
}
