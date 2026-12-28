use std::sync::Arc;

use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_style::{CallableKind, Index};

use crate::diagnostics::ScssCallableAnalyzer;
use crate::diagnostics::test_support::check_problems;

const STOREFRONT: &str = "/project/src/Resources/app/storefront/src/scss";
const ADMINISTRATION: &str = "/project/src/Resources/app/administration/src";

fn styles(files: &[(&str, &str)]) -> (tempfile::TempDir, Arc<Index>) {
    let dir = tempfile::tempdir().unwrap();
    let index = Arc::new(Index::new(dir.path(), None).unwrap());
    for (path, source) in files {
        index
            .index(&ParsedFile::new(*path, source.as_bytes().to_vec()))
            .unwrap();
    }
    (dir, index)
}

/// Checks the includes of `fixture` as the Storefront's `base.scss`.
fn check(files: &[(&str, &str)], fixture: &str) -> Vec<String> {
    check_kind(CallableKind::Mixin, files, fixture)
}

/// Checks the function calls of `fixture` as the Storefront's `base.scss`.
fn check_functions(files: &[(&str, &str)], fixture: &str) -> Vec<String> {
    check_kind(CallableKind::Function, files, fixture)
}

fn check_kind(kind: CallableKind, files: &[(&str, &str)], fixture: &str) -> Vec<String> {
    let (_dir, index) = styles(files);
    let (_, problems) = check_problems(
        &ScssCallableAnalyzer::new(kind, Some(index), None),
        &format!("file://{STOREFRONT}/base.scss"),
        fixture,
    );
    problems
        .into_iter()
        .map(|problem| problem.message)
        .collect()
}

#[test]
fn arguments_are_checked_against_indexed_and_live_mixins() {
    let mixins = format!("{STOREFRONT}/_mixins.scss");
    let messages = check(
        &[(&mixins, "@mixin badge($color, $border, $size: 1rem) {}")],
        "@mixin local($a) {}
.a {
  @include badge(red, blue);
  @include badge($border: blue, $color: red);
  @include badge($values...);
  @include {|scss.mixin.missing-argument:badge|};
  @include {|scss.mixin.missing-argument:badge|}(red, $size: 1px);
  @include badge(red, blue, 1px, {|scss.mixin.invalid-argument:2px|});
  @include badge(red, blue, {|scss.mixin.invalid-argument:$width: 1px|});
  @include badge(red, blue, {|scss.mixin.invalid-argument:$color: red|});
  @include {|scss.mixin.missing-argument:local|}();
}",
    );
    assert_eq!(
        messages,
        [
            "SCSS mixin 'badge' requires the arguments $color, $border",
            "SCSS mixin 'badge' requires the argument $border",
            "SCSS mixin 'badge' takes only 3 arguments",
            "SCSS mixin 'badge' has no parameter $width",
            "$color is already passed to SCSS mixin 'badge' by position",
            "SCSS mixin 'local' requires the argument $a",
        ]
    );
}

#[test]
fn problems_point_to_the_definition() {
    let mixins = format!("{STOREFRONT}/_mixins.scss");
    let (_dir, index) = styles(&[(&mixins, "\n@mixin badge($color) {}")]);
    let (_, problems) = check_problems(
        &ScssCallableAnalyzer::new(CallableKind::Mixin, Some(index), None),
        &format!("file://{STOREFRONT}/base.scss"),
        ".a { @include {|scss.mixin.missing-argument:badge|}; }",
    );
    let related = &problems[0].related_information[0];
    assert_eq!(related.location.uri, format!("file://{mixins}"));
    assert_eq!(related.location.range.start.line, 1);
}

#[test]
fn one_accepting_definition_is_enough() {
    let first = format!("{STOREFRONT}/_a.scss");
    let second = format!("{STOREFRONT}/_b.scss");
    check(
        &[
            (&first, "@mixin size($width, $height) {}"),
            (&second, "@mixin size($size) {}"),
        ],
        ".a { @include size(1px); @include size(1px, 2px); }",
    );
}

#[test]
fn definitions_of_the_other_application_are_not_used() {
    let administration = format!("{ADMINISTRATION}/mixins.scss");
    let storefront = format!("{STOREFRONT}/_mixins.scss");
    check(
        &[
            (&administration, "@mixin size($size) {}"),
            (&storefront, "@mixin size($width, $height) {}"),
        ],
        ".a { @include {|scss.mixin.missing-argument:size|}(1px); }",
    );
    // Only the other application has it: nothing to check against.
    check(
        &[(&administration, "@mixin size($size) {}")],
        ".a { @include size; }",
    );
}

#[test]
fn unsaved_definitions_win_over_the_index() {
    let own = format!("{STOREFRONT}/base.scss");
    check(
        &[(&own, "@mixin badge($color) {}")],
        "@mixin badge($color: red) {} .a { @include badge; }",
    );
}

#[test]
fn unknown_mixins_need_the_mixins_of_the_core() {
    let bootstrap = "/project/vendor/shopware/storefront/Resources/app/storefront/vendor/bootstrap/scss/mixins/_breakpoints.scss";
    let breakpoints = "@mixin media-breakpoint-up($name, $breakpoints: ()) { @content; }";
    check(&[], ".a { @include media-breakpoint-upp(md) {} }");
    let messages = check(
        &[(bootstrap, breakpoints)],
        ".a { @include {|scss.mixin.unknown:media-breakpoint-upp|}(md) {} @include prefix-#{$a}; }",
    );
    assert_eq!(
        messages,
        ["SCSS mixin 'media-breakpoint-upp' is not defined"]
    );
    check(
        &[(bootstrap, breakpoints)],
        "@use \"theme\" as *;\n.a { @include maybe-prefixed; }",
    );
}

#[test]
fn namespaced_includes_are_checked_against_their_module() {
    let theme = format!("{STOREFRONT}/_theme.scss");
    let other = format!("{STOREFRONT}/_other.scss");
    check(
        &[
            (&theme, "@mixin badge($color) {}"),
            (&other, "@mixin badge() {} @mixin load-css() {}"),
        ],
        "@use \"sass:meta\";
@use \"theme\";
@use \"library\";
.a {
  @include theme.{|scss.mixin.missing-argument:badge|};
  @include library.badge(1, 2);
  @include undeclared.badge(1, 2);
  @include meta.load-css(\"theme\");
}",
    );
}

#[test]
fn function_calls_are_checked_wherever_a_value_is() {
    let functions = format!("{STOREFRONT}/_functions.scss");
    let messages = check_functions(
        &[(
            &functions,
            "@function divide($dividend, $divisor, $precision: 10) { @return 1; } @mixin divide() {}",
        )],
        "$a: divide(1, 2);
$b: (key: {|scss.function.missing-argument:divide|}(1));
@function own($x: {|scss.function.missing-argument:divide|}(1)) { @return {|scss.function.missing-argument:divide|}(); }
.a-#{divide(1, 2, 3, {|scss.function.invalid-argument:4|})} {
  width: calc(100% - #{divide(1, $divisor: 2)});
  height: -divide(1);
  content: \"divide(1) #{divide(1, 2)} #{{|scss.function.missing-argument:divide|}(1)}\";
  @include divide(divide(1, 2, {|scss.function.invalid-argument:$scale: 1|}));
  @if divide($values...) == own() { b: own(1, {|scss.function.invalid-argument:2|}); }
}",
    );
    assert_eq!(
        messages,
        [
            "SCSS function 'divide' requires the argument $divisor",
            "SCSS function 'divide' requires the argument $divisor",
            "SCSS function 'divide' requires the arguments $dividend, $divisor",
            "SCSS function 'divide' takes only 3 arguments",
            "SCSS function 'divide' requires the argument $divisor",
            "SCSS function 'divide' has no parameter $scale",
            "SCSS function 'own' takes only 1 argument",
        ]
    );
}

#[test]
fn functions_without_a_visible_definition_are_css() {
    let theme = format!("{STOREFRONT}/_theme.scss");
    let administration = format!("{ADMINISTRATION}/functions.scss");
    check_functions(
        &[
            (&theme, "@function scale($step) { @return $step; }"),
            (&administration, "@function gap($a, $b) { @return $a; }"),
        ],
        "@use \"sass:math\";
.a:not(.b) { transform: scale(1, 2); b: gap(1); c: unknown(); d: math.div(1); }",
    );
    // Its own function replaces the one of CSS.
    check_functions(
        &[],
        "@function scale($step) { @return $step; } .a { b: scale(1, {|scss.function.invalid-argument:2|}); }",
    );
}
