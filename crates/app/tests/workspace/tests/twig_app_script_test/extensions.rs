//! Struct extensions connect the script or class that adds them with the
//! templates that read them.
use std::path::Path;

use super::{
    TestClient, file_uri, has_label, json, live_requests, suggestion, workspace_server, write_file,
};

const SCRIPT: &str = "{% set currentCategory = hook.page.category %}
{% do hook.page.addArrayExtension('cogiCategoryName', {
    categoryName: currentCategory.name,
    category: currentCategory,
    nested: {label: 'x'}
}) %}
{% do hook.page.addExtension('cogiCategory', currentCategory) %}
{% set currentName = currentCategory %}{% set many = {bulk: currentCategory, 'bulk-quoted': currentCategory, (dynamic): 1, currentName} %}
{% do hook.other.addExtensions(many) %}{% do hook.page.addExtensions(many) %}
{% do hook.page.addExtensions({direct: hook.page.category}) %}";
const HEAD: &str =
    r"{# @var page \App\ProductPage #}{# @var other \App\Other #}{# @var file \SplFileInfo #}";

struct Fixture {
    script: String,
    subscriber: String,
    classes: String,
    view: String,
}

fn fixture(root: &Path) -> Fixture {
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    write_file(
        root,
        "src/Struct.php",
        r"<?php namespace Shopware\Core\Framework\Struct;
        abstract class Struct {
            /** @var array<string, Struct> */
            protected array $extensions = [];
            public function addExtension(string $name, Struct $extension): void {}
            /** @param array<string, mixed> $extension */
            public function addArrayExtension(string $name, array $extension): void {}
            public function getExtension(string $name): ?Struct {}
            public function hasExtension(string $name): bool {}
            /** @return array<string, Struct> */
            public function getExtensions(): array {}
        }
        class ArrayStruct extends Struct implements \ArrayAccess {
            public function get(string $key): mixed {}
        }",
    );
    let classes = file_uri(&write_file(
        root,
        "src/Classes.php",
        r"<?php namespace App;
        use Shopware\Core\Framework\Struct\Struct;
        class ProductHook {
            const HOOK_NAME = 'product-page-loaded';
            public function getPage(): ProductPage {}
            public function getOther(): Other {}
        }
        class Page extends Struct {}
        class ProductPage extends Page { public function getCategory(): Category {} }
        class Other extends Struct {}
        class Category extends Struct { public function getName(): string {} }
        class PageEvent { public function getPage(): ProductPage {} }",
    ));
    let subscriber = file_uri(&write_file(
        root,
        "src/Subscriber.php",
        r"<?php namespace App;
use Shopware\Core\Framework\Struct\ArrayStruct;
class Subscriber {
    private const NAME = 'phpConstant'; private const BULK = 'phpBulkConstant';
    public function onPage(PageEvent $event, Category $category): void {
        $data = new ArrayStruct(['title' => 'x', 'main' => $category]);
        $event->getPage()->addExtension('phpData', $data);
        $event->getPage()->addExtension(self::NAME, $category);
        $event->getPage()->addArrayExtension('phpArray', ['count' => 1]);
        $event->getPage()->addExtension($category->getName(), $category);
        $event->getPage()->addExtensions([
            'phpBulk' => $data,
            self::BULK => new ArrayStruct(['inner' => $category]),
            $category->getName() => $category,
        ]);
    }
    public function onOther(Other $other): void {
        $other->addExtension('phpOther', new Category());
    }
}",
    ));
    Fixture {
        script: file_uri(&write_file(
            root,
            "custom/apps/Demo/Resources/scripts/product-page-loaded/main.twig",
            SCRIPT,
        )),
        view: file_uri(&write_file(
            root,
            "custom/apps/Demo/Resources/views/storefront/page.html.twig",
            "",
        )),
        subscriber,
        classes,
    }
}

#[test]
fn templates_follow_struct_extensions_to_scripts_and_php() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    let files = fixture(root);
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let mut request = live_requests(&client, &files.view);
    let mut send = |method: &str, text: &str| request(method, &format!("{HEAD}{text}"));

    // (read, file, line, column) of the declaration.
    for (text, uri, line, column) in [
        (
            "{{ page.getExtension('cogi<caret>CategoryName').categoryName }}",
            &files.script,
            1,
            35,
        ),
        (
            "{% if page.hasExtension('cogi<caret>CategoryName') %}{% endif %}",
            &files.script,
            1,
            35,
        ),
        (
            "{{ page.extensions.cogi<caret>CategoryName }}",
            &files.script,
            1,
            35,
        ),
        (
            "{{ page.extensions['cogi<caret>CategoryName'] }}",
            &files.script,
            1,
            35,
        ),
        (
            "{{ page.getExtension('cogiCategoryName').category<caret>Name }}",
            &files.script,
            2,
            4,
        ),
        (
            "{{ page.extensions.cogiCategoryName.category<caret>Name }}",
            &files.script,
            2,
            4,
        ),
        (
            "{% set ext = page.extensions.cogiCategoryName %}{{ ext.category<caret>Name }}",
            &files.script,
            2,
            4,
        ),
        (
            "{{ page.getExtension('cogiCategoryName').nested.la<caret>bel }}",
            &files.script,
            4,
            13,
        ),
        (
            "{{ page.getExtension('php<caret>Data') }}",
            &files.subscriber,
            6,
            41,
        ),
        (
            "{{ page.getExtension('php<caret>Constant') }}",
            &files.subscriber,
            7,
            40,
        ),
        (
            "{{ page.getExtension('phpData').ti<caret>tle }}",
            &files.subscriber,
            5,
            34,
        ),
        (
            "{{ page.getExtension('phpArray').co<caret>unt }}",
            &files.subscriber,
            8,
            59,
        ),
        (
            "{{ page.getExtension('bu<caret>lk') }}",
            &files.script,
            7,
            54,
        ),
        (
            "{{ page.getExtension('bulk-<caret>quoted') }}",
            &files.script,
            7,
            78,
        ),
        (
            "{{ page.getExtension('dir<caret>ect') }}",
            &files.script,
            9,
            31,
        ),
        (
            "{{ page.getExtension('php<caret>Bulk') }}",
            &files.subscriber,
            11,
            13,
        ),
        (
            "{{ page.getExtension('phpBulk<caret>Constant') }}",
            &files.subscriber,
            12,
            12,
        ),
        (
            "{{ page.getExtension('phpBulkConstant').in<caret>ner }}",
            &files.subscriber,
            12,
            44,
        ),
        (
            "{{ page.extensions.bulk.na<caret>me }}",
            &files.classes,
            10,
            56,
        ),
        (
            "{{ page.extensions.currentName.na<caret>me }}",
            &files.classes,
            10,
            56,
        ),
        (
            "{{ other.extensions.bulk.na<caret>me }}",
            &files.classes,
            10,
            56,
        ),
        (
            "{{ page.extensions.phpBulk.main.na<caret>me }}",
            &files.classes,
            10,
            56,
        ),
        (
            "{{ page.extensions.phpBulkConstant.inner.na<caret>me }}",
            &files.classes,
            10,
            56,
        ),
        // Members of the stored object continue into its PHP class.
        (
            "{{ page.getExtension('cogiCategoryName').category.na<caret>me }}",
            &files.classes,
            10,
            56,
        ),
        (
            "{{ page.getExtension('cogiCategory').na<caret>me }}",
            &files.classes,
            10,
            56,
        ),
        (
            "{{ page.extensions.phpData.main.na<caret>me }}",
            &files.classes,
            10,
            56,
        ),
    ] {
        let found = send("textDocument/definition", text);
        assert_eq!(found.as_array().map(Vec::len), Some(1), "{text}: {found}");
        assert_eq!(found[0]["uri"], *uri, "{text}: {found}");
        assert_eq!(
            found[0]["range"]["start"],
            json!({"line": line, "character": column}),
            "{text}"
        );
    }

    for text in [
        "{{ page.getExtension('<caret>') }}",
        "{{ page.getExtension(<caret>) }}",
        "{{ page.hasExtension('cogi<caret>') }}",
        "{{ page.extensions['<caret>'] }}",
        "{{ page.extensions.<caret> }}",
        "{{ page.extensions.cog<caret> }}",
    ] {
        let items = send("textDocument/completion", text);
        for name in [
            "cogiCategoryName",
            "cogiCategory",
            "phpData",
            "phpConstant",
            "phpArray",
        ] {
            suggestion(&items, name);
        }
        assert!(!has_label(&items, "phpOther"), "{text}: {items}");
    }
    let items = send(
        "textDocument/completion",
        "{{ page.getExtension('co<caret>gi') }}",
    );
    let edit = &suggestion(&items, "cogiCategoryName")["textEdit"];
    let start = HEAD.len() + "{{ page.getExtension('".len();
    assert_eq!(edit["range"]["start"]["character"], start);
    assert_eq!(edit["range"]["end"]["character"], start + 4);
    let items = send(
        "textDocument/completion",
        "{{ page.getExtension(<caret>) }}",
    );
    assert_eq!(
        suggestion(&items, "phpData")["textEdit"]["newText"],
        "'phpData'"
    );

    for (text, label, detail) in [
        (
            "{{ page.getExtension('cogiCategoryName').<caret> }}",
            "categoryName",
            "string",
        ),
        (
            "{{ page.getExtension('cogiCategoryName').cat<caret> }}",
            "category",
            r"App\Category",
        ),
        (
            "{{ page.extensions.cogiCategoryName.category.<caret> }}",
            "name",
            "string",
        ),
        (
            "{{ page.extensions['cogiCategoryName'].nested.<caret> }}",
            "label",
            "string",
        ),
        (
            "{{ page.getExtension('cogiCategoryName')['category'].<caret> }}",
            "name",
            "string",
        ),
        (
            "{{ page.getExtension('phpData').<caret> }}",
            "main",
            r"App\Category",
        ),
        (
            "{{ page.getExtension('phpConstant').<caret> }}",
            "name",
            "string",
        ),
    ] {
        let items = send("textDocument/completion", text);
        let item = suggestion(&items, label);
        assert!(
            item["detail"].as_str().unwrap().contains(detail),
            "{text}: {item}"
        );
    }

    let hover = send(
        "textDocument/hover",
        "{{ page.getExtension('cogi<caret>CategoryName') }}",
    );
    let text = hover["contents"]["value"].as_str().unwrap();
    assert!(text.contains("categoryName:string"), "{text}");
    assert!(text.contains("main.twig:2"), "{text}");
    let hover = send(
        "textDocument/hover",
        "{{ page.getExtension('cogiCategoryName').category<caret>Name }}",
    );
    assert!(hover.to_string().contains("string"), "{hover}");

    // Another struct, an unrelated getExtension() and computed names.
    for text in [
        "{{ other.getExtension('cogi<caret>CategoryName') }}",
        "{{ file.getExtension('cogi<caret>CategoryName') }}",
        "{{ page.getExtension('mis<caret>sing') }}",
        "{{ page.getExtension('cogiCategory' ~ 'Na<caret>me') }}",
    ] {
        let found = send("textDocument/definition", text);
        assert!(!found.to_string().contains("main.twig"), "{text}: {found}");
    }
    let items = send(
        "textDocument/completion",
        "{{ other.getExtension('<caret>') }}",
    );
    suggestion(&items, "phpOther");
    assert!(!has_label(&items, "cogiCategoryName"), "{items}");
    drop(request);
    client.shutdown().unwrap();
}

#[test]
fn struct_extensions_follow_unsaved_scripts() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    let files = fixture(root);
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    client.open(
        &files.script,
        1,
        &format!("\n{}", SCRIPT.replace("cogiCategoryName", "renamed")),
    );
    let mut request = live_requests(&client, &files.view);
    let mut send = |method: &str, text: &str| request(method, &format!("{HEAD}{text}"));
    let items = send(
        "textDocument/completion",
        "{{ page.getExtension('<caret>') }}",
    );
    suggestion(&items, "renamed");
    assert!(!has_label(&items, "cogiCategoryName"), "{items}");
    let found = send(
        "textDocument/definition",
        "{{ page.extensions.renamed.category<caret>Name }}",
    );
    assert_eq!(
        found[0]["range"]["start"],
        json!({"line": 3, "character": 4})
    );

    // A script that reads its own extension must not recurse forever.
    client.change(
        &files.script,
        2,
        "{% do hook.page.addExtension('loop', hook.page.getExtension('loop')) %}",
    );
    let found = send(
        "textDocument/definition",
        "{{ page.getExtension('lo<caret>op').name }}",
    );
    assert_eq!(found[0]["uri"], files.script);
    send(
        "textDocument/completion",
        "{{ page.getExtension('loop').<caret> }}",
    );
    drop(request);
    client.shutdown().unwrap();
}

#[test]
fn struct_extensions_survive_a_restart_and_respect_the_script_domain() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    let files = fixture(root);
    for (enabled, config) in [
        (true, json!({})),
        (true, json!({})),
        (
            false,
            json!({"configuration":{"domains":{"shopware.appScripts":false}}}),
        ),
    ] {
        let server = workspace_server(root, cache.path());
        let client = TestClient::start(&server);
        client.initialize(root, config);
        client.wait_notification("shopware/indexingCompleted");
        let mut send = live_requests(&client, &files.view);
        let items = send(
            "textDocument/completion",
            &format!("{HEAD}{{{{ page.getExtension('<caret>') }}}}"),
        );
        suggestion(&items, "phpData");
        assert_eq!(has_label(&items, "cogiCategoryName"), enabled, "{items}");
        drop(send);
        client.shutdown().unwrap();
    }
}
