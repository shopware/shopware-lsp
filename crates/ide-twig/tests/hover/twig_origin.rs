use std::sync::Arc;

use crate::common::*;
use swlsp_ide_twig::hover::TwigHoverProvider;
use swlsp_lsp::TextDocument;
use swlsp_twig::TwigIndexer;

const CLASSES: &str = r"<?php
namespace App;
/** @implements \IteratorAggregate<string, CmsSectionEntity> */
class CmsSectionCollection implements \IteratorAggregate {}
class CmsSectionEntity {
    public function getBackgroundColor(): ?string {return null;}
}
class CmsPageEntity {
    public function getSections(): CmsSectionCollection {return new CmsSectionCollection();}
}";

const DETAIL: &str = r"{# @var cmsPage \App\CmsPageEntity #}
{% for section in cmsPage.sections %}
    {% set sectionBgColor = section.backgroundColor %}
    {{ sectionBgColor }}
{% endfor %}";

fn detail_hover(provider: &TwigHoverProvider, path: &std::path::Path, needle: &str) -> String {
    let request = request_at_position(
        TextDocument::new(uri(path), DETAIL, 1),
        DETAIL.rfind(needle).unwrap() + 1,
    );
    let result = hover(provider, &request).expect("hover");
    let range = result.range.unwrap();
    let index = request.line_index().unwrap();
    let start = index.offset_utf16(range.start.line, range.start.character) as usize;
    let end = index.offset_utf16(range.end.line, range.end.character) as usize;
    assert_eq!(&DETAIL[start..end], needle);
    result.contents.value
}

#[test]
fn traces_collection_loop_to_getters_declaration_and_possible_callers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let model = root.join("src/Cms Model.php");
    write(&model, CLASSES);
    let php = php_index(&root.join("php"), &[(&p(&model), CLASSES)]);
    let twig = Arc::new(TwigIndexer::new(root.join("twig"), None).unwrap());
    let detail = root.join("templates/detail.html.twig");
    let caller = root.join("templates/product-detail.html.twig");
    for (name, text) in [
        ("detail.html.twig", DETAIL),
        (
            "index.html.twig",
            "{% sw_include 'detail.html.twig' with {cmsPage: landing.cmsPage} %}",
        ),
        (
            "product-detail.html.twig",
            "{% include 'detail.html.twig' with {cmsPage: page.cmsPage} only %}",
        ),
        ("skip.html.twig", "{% include 'detail.html.twig' only %}"),
        (
            "dynamic.html.twig",
            "{% include 'detail.html.twig' with bag %}",
        ),
    ] {
        let path = root.join("templates").join(name);
        write(&path, text);
        index_file(&*twig, &p(&path), text);
    }
    let provider = TwigHoverProvider::new(p(root), None, Some(php), Some(twig.clone()));
    let result = detail_hover(&provider, &detail, "backgroundColor");
    let mut rest = result.as_str();
    for text in [
        "CmsSectionEntity::getBackgroundColor(): null|string",
        "**Origin**",
        "`section.backgroundColor`",
        "CmsSectionEntity::getBackgroundColor()",
        "Cms%20Model.php#L6,",
        "section in cmsPage.sections",
        "detail.html.twig#L2,8",
        "`CmsSectionEntity`",
        "CmsPageEntity::getSections()",
        "Cms%20Model.php#L9,",
        "`CmsSectionCollection`",
        "@var `cmsPage`",
        "detail.html.twig#L1,9",
        "`CmsPageEntity`",
        "**Possible callers**",
        "cmsPage: landing.cmsPage",
        "index.html.twig:1",
        "cmsPage: page.cmsPage",
        "product-detail.html.twig:1",
    ] {
        rest = rest
            .split_once(text)
            .unwrap_or_else(|| panic!("missing {text:?} in {result}"))
            .1;
    }
    assert!(!result.contains("skip.html.twig") && !result.contains("dynamic.html.twig"));
    let local = detail_hover(&provider, &detail, "sectionBgColor");
    assert!(local.contains("sectionBgColor = section.backgroundColor"));
    assert!(local.contains("CmsSectionEntity::getBackgroundColor()"));
    assert!(local.contains("cmsPage: page.cmsPage"));
    let header = detail_hover(&provider, &detail, "cmsPage");
    assert!(header.contains("Declared type") && header.contains("cmsPage: landing.cmsPage"));

    let edited = "\n\n🌲 {% include 'detail.html.twig' with {cmsPage: preview} only %}";
    twig.set_open_template(&p(&caller), Some(&swlsp_parser_twig::parse(edited).tree));
    let live = detail_hover(&provider, &detail, "backgroundColor");
    assert!(!live.contains("page.cmsPage"));
    let column = edited
        .lines()
        .last()
        .unwrap()
        .split_once("preview")
        .unwrap()
        .0
        .encode_utf16()
        .count()
        + 1;
    assert!(
        live.contains(&format!("{}#L3,{column})", uri(&caller))),
        "{live}"
    );
    twig.set_open_template(&p(&caller), None);
    assert_eq!(result, detail_hover(&provider, &detail, "backgroundColor"));
}

#[test]
fn traces_forwarded_context_to_only_argument_and_controller() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let controller = root.join("src/Controller.php");
    let source = r"<?php
class Controller {
    public function index(string $title) {
        return $this->render('page.html.twig', ['title' => $title]);
    }
}";
    write(&controller, source);
    let php = php_index(&root.join("php"), &[(&p(&controller), source)]);
    let twig = Arc::new(TwigIndexer::new(root.join("twig"), None).unwrap());
    let card = "{{ caption }}";
    for (name, text) in [
        (
            "page.html.twig",
            "{% set label = title %}{{ include('box.html.twig', {caption: label}, false) }}",
        ),
        ("box.html.twig", "{% include 'card.html.twig' %}"),
        ("card.html.twig", card),
    ] {
        let path = root.join("templates").join(name);
        write(&path, text);
        index_file(&*twig, &p(&path), text);
    }
    let provider = TwigHoverProvider::new(p(root), None, Some(php), Some(twig));
    let request = request_at_position(
        TextDocument::new(uri(&root.join("templates/card.html.twig")), card, 1),
        4,
    );
    let text = hover(&provider, &request).unwrap().contents.value;
    for part in [
        "Inherited Twig variable",
        "box.html.twig:1",
        "caption: label",
        "label = title",
        "render `title`",
        "Controller.php#L4,",
    ] {
        assert!(text.contains(part), "missing {part:?} in {text}");
    }
}

#[test]
fn guarded_hover_retains_the_declaration_and_uses_the_branch_type() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let model = root.join("Model.php");
    write(&model, CLASSES);
    let php = php_index(&root.join("php"), &[(&p(&model), CLASSES)]);
    let provider = TwigHoverProvider::new(p(root), None, Some(php), None);
    let source = r"{# @var item \App\CmsPageEntity|\App\CmsSectionEntity #}
{% if item is instanceof('App\\CmsSectionEntity') %}{{ item }}{% endif %}{{ item }}";
    let document = || TextDocument::new(uri(&root.join("view.html.twig")), source, 1);
    let inside = request_at_position(document(), source.find("item }}").unwrap() + 1);
    let result = hover(&provider, &inside).unwrap().contents.value;
    assert!(
        result.contains("Declared type")
            && result.contains(r"**Type in this branch** `App\CmsSectionEntity`"),
        "{result}"
    );
    let outside = request_at_position(document(), source.rfind("item }}").unwrap() + 1);
    let result = hover(&provider, &outside).unwrap().contents.value;
    assert!(!result.contains("Type in this branch"), "{result}");
}
