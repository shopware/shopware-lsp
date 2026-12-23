use std::sync::Arc;

use crate::common::*;
use swlsp_ide_twig::hover::TwigHoverProvider;
use swlsp_lsp::TextDocument;
use swlsp_lsp_protocol as protocol;
use swlsp_twig::TwigIndexer;

fn hover_range_text(source: &str, document: &TextDocument, range: protocol::Range) -> String {
    let lines = document.line_index();
    let start = lines.offset_utf16(range.start.line, range.start.character) as usize;
    let end = lines.offset_utf16(range.end.line, range.end.character) as usize;
    source[start..end].to_owned()
}

fn member_hover(class: &str, source: &str, needle: &str) -> (protocol::Hover, String) {
    let cache = tempfile::tempdir().unwrap();
    let php = php_index(
        &cache.path().join("php"),
        &[("/project/src/Bar.php", class)],
    );
    let twig = Arc::new(TwigIndexer::new(cache.path().join("twig"), None).unwrap());
    let uri = "file:///project/templates/page.html.twig";
    let request = request_at(
        TextDocument::new(uri, source, 1),
        source.rfind(needle).unwrap() + 1,
    );
    let result = hover(
        &TwigHoverProvider::new("/project", None, Some(php), Some(twig)),
        &request,
    )
    .expect("hover");
    let text = hover_range_text(
        source,
        &TextDocument::new(uri, source, 1),
        result.range.expect("range"),
    );
    (result, text)
}

#[test]
fn twig_php_member_hover_shows_deprecation() {
    let (result, text) = member_hover(
        r"<?php
namespace Foo;
class Bar {
    /**
     * Legacy accessor.
     *
     * @deprecated
     */
    public function getDeprecated(): static { return $this; }
}",
        r"{# @var bar \Foo\Bar #} {{ bar.deprecated }}",
        "deprecated",
    );
    let value = &result.contents.value;
    assert!(value.contains("Foo\\Bar::getDeprecated"));
    assert!(value.contains("Legacy accessor"));
    assert!(value.contains("**Deprecated**"));
    assert_eq!(text, "deprecated");
}

#[test]
fn collection_loop_hover_resolves_target_receiver_and_getter() {
    let php = r"<?php
namespace App;
/** @implements \IteratorAggregate<string, Section> */
class Sections implements \IteratorAggregate {}
class Section { public function getBackgroundColor(): ?string { return null; } }";
    let source = r"{# @var sections \App\Sections #}
{% for id, section in sections %}
    {% set sectionBgColor = section.backgroundColor %}
{% endfor %}";
    for (needle, expected, ty) in [
        ("id,", "id", "string"),
        ("section in", "section", r"App\Section"),
        ("section.", "section", r"App\Section"),
        (
            "backgroundColor",
            "backgroundColor",
            r"App\Section::getBackgroundColor(): null|string",
        ),
    ] {
        let (result, text) = member_hover(php, source, needle);
        assert_eq!(text, expected);
        assert!(result.contents.value.contains(ty), "{result:?}");
    }
}

#[test]
fn twig_php_class_constant_hover() {
    let (result, text) = member_hover(
        r"<?php
namespace Foo;
class Bar {
    /** The model kind. */
    public const KIND = 'bar';
}",
        r"{# @var bar \Foo\Bar #} {{ bar.KIND }}",
        "KIND",
    );
    let value = &result.contents.value;
    assert!(value.contains("Foo\\Bar::KIND"));
    assert!(value.contains("The model kind"));
    assert_eq!(text, "KIND");
}

#[test]
fn assigned_variable_hover_shows_type_and_origin_in_condition() {
    let (hover, range) = member_hover(
        "<?php class Product {public function getColor(): ?string {return null;}}",
        r"{# @var product \Product #}{% set color = product.color %}{% if color %}{% endif %}",
        "color",
    );
    assert_eq!(range, "color");
    assert!(hover.contents.value.contains("null|string"));
    assert!(hover.contents.value.contains("color = product.color"));

    let (unknown, range) = member_hover(
        "<?php class Product {}",
        r"{% set label = missing %}{{ label }}",
        "label",
    );
    assert_eq!(range, "label");
    assert!(!unknown.contents.value.contains("unknown"), "{unknown:?}");
    assert!(unknown.contents.value.contains("label = missing"));
}
