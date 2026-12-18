use super::*;
use crate::inspections::test_support::{check_diagnostics, check_fix, fix_context};

const URI: &str = "file:///workspace/Live.php";

#[test]
fn returns_the_expression_in_place_and_rejects_stale_fixes() {
    let fixture = "<?php function f() {\r\n    {|php.uselessVariable:$résultat|} = build(\r\n        '😀', /* unit */ 3,\r\n    );\r\n    // keep\r\n    return $résultat; // done\r\n}";
    let expected = "<?php function f() {\r\n    // keep\r\n    return build(\r\n        '😀', /* unit */ 3,\r\n    ); // done\r\n}";
    let (document, problems) = check_diagnostics(&UselessVariable, URI, fixture);
    let problem = &problems[0];
    assert_eq!(problem.tags, [protocol::DiagnosticTag::UNNECESSARY]);
    let action = check_fix(&UselessVariable, URI, fixture, FIX, expected);
    assert_eq!(
        action.title,
        "Return expression directly without '$résultat'"
    );
    assert!(action.preferred);
    assert_eq!(action.resolution, FixResolution::Lazy);
    check_diagnostics(&UselessVariable, URI, expected);

    let mut fix = fix_context(&document, problem, &problem.fixes[0], None);
    fix.document = Arc::new(TextDocument::new(URI, document.source(), 2));
    let error = ReturnDirectly
        .build(&Context::background(), &fix)
        .unwrap_err();
    assert!(
        error
            .downcast_ref::<HandleError>()
            .is_some_and(HandleError::is_stale)
    );
}

#[test]
fn matches_in_each_statement_list_and_isolates_nested_scopes() {
    check_diagnostics(
        &UselessVariable,
        URI,
        r#"<?php
class C {
    function run($flag) {
        $callback = function (&$x) { $x = 0; return $x; };
        if ($flag) {
            {|php.uselessVariable:$x|} = new C(); return $x;
        } else {
            {|php.uselessVariable:$x|} = [1, 2]; return $x;
        }
    }
}
function f($x) {
    switch ($x) {
        case 1: {|php.uselessVariable:$a|} = true; return $a;
        default: {|php.uselessVariable:$b|} = false; return $b;
    }
}
$fn = function () use ($x, &$other) { {|php.uselessVariable:$x|} = 1; return $x; };
function withAnonClass() {
    $obj = new class {
        public int $prop {
            &get {
                extract($data);
                $a = 1;
                return $a;
            }
        }
        public function m() {
            {|php.uselessVariable:$b|} = 2; return $b;
        }
    };
    {|php.uselessVariable:$a|} = $obj; return $a;
}
"#,
    );
    check_fix(
        &UselessVariable,
        URI,
        "<?php function f() { try { {|php.uselessVariable:$a|}=new C();return $a; } finally { logDone(); } }",
        FIX,
        "<?php function f() { try { return new C(); } finally { logDone(); } }",
    );
}

#[test]
fn skips_non_adjacent_non_local_and_incomplete_pairs() {
    for body in [
        "$a = 1; return $b;",
        "$a = 1; return $a + 1;",
        "$a = 1; useIt($a); return $a;",
        "$a = 1; ?>text<?php return $a;",
        "$a += 1; return $a;",
        "$a ??= 1; return $a;",
        "$a->x = 1; return $a->x;",
        "$a[0] = 1; return $a[0];",
        "$$a = 1; return $$a;",
        "call($a = 1); return $a;",
        "$a = ; return $a;",
        "$a = 1 return $a;",
        "$a = 1; return $a",
        "// reason\n$a = 1; return $a;",
        "$a = /* reason */ 1; return $a;",
        "$a = 1; // log($a);\nreturn $a;",
        "$a = 1; /** @var int */ return $a;",
        "$a = 1; /** @phpstan-var int */ return $a;",
        "$a = 1; /** @psalm-var int */ return $a;",
        "$a = 1; return /* reason */ $a;",
        "$a = new DateTimeImmutable(); $a = $a->setTime(1, 2); return $a;",
    ] {
        check_diagnostics(
            &UselessVariable,
            URI,
            &format!("<?php function f() {{ {body} }}"),
        );
    }
}

#[test]
fn keeps_observable_writes() {
    for code in [
        "$a = 1; return $a;",
        "function &f() { if (true) { $a = 1; return $a; } }",
        "function f(&$a) { $a = 1; return $a; }",
        "function f() { static $a = 0; $a = 1; return $a; }",
        "function f() { global $$key; $a = 1; return $a; }",
        "function f() { $$key =& $b; $a = 1; return $a; }",
        "function f() { extract($data, EXTR_REFS); $a = 1; return $a; }",
        "function f() { $a = \n __LINE__; return $a; }",
        "function f() { global $a; $a = 1; return $a; }",
        "function f() { $_SESSION = []; return $_SESSION; }",
        "function f() { $b =& $a; $a = 1; return $a; }",
        "function f() { $a =& $b; $a = 1; return $a; }",
        "function f() { $a =& $b; return $a; }",
        "function f() { $a = function () use (&$a) { $a(); }; return $a; }",
        "function f() { foreach ($xs as &$a) { $a = 1; return $a; } }",
        "function f($xs) { list($x, &$a) = $xs; $a = 1; return $a; }",
        "function f($xs) { foreach ($xs as list($x, &$a)) { $a = 1; return $a; } }",
        "$fn = function () use (&$a) { $a = 1; return $a; };",
        "function f() { return new class { public int $p { &get { $a = 1; return $a; } } }; }",
        "function f() { try { if ($b) { $a = 1; return $a; } } finally { logIt($a); } }",
        "function f() { try {} catch (Exception $e) { $a = 1; return $a; } finally { echo \"$a\"; } }",
        "function f() { try { $a = 1; return $a; } finally { compact('a'); } }",
        "function f($a) { try { $a = 1; return $a; } finally { func_get_args(); } }",
        "function f($a) { try { $a = 1; return $a; } finally { func_get_arg(0); } }",
        "function f($a) { try { $a = 1; return $a; } finally { debug_backtrace(); } }",
    ] {
        check_diagnostics(&UselessVariable, URI, &format!("<?php {code}"));
    }
}
