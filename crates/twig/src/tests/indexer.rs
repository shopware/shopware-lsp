use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use swlsp_indexer::{CancelToken, FileScanner, Indexer, ParsedFile};
use swlsp_php::PhpIndex;

use crate::*;

fn file(path: &str, source: &str) -> ParsedFile {
    ParsedFile::new(path, source.as_bytes().to_vec())
}

fn s(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', std::path::MAIN_SEPARATOR_STR)
}

fn write(path: &Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

pub(super) fn php_index(dir: &Path) -> PhpIndex {
    PhpIndex::open(dir, None).unwrap()
}

pub(super) fn index_php(index: &PhpIndex, path: &str, source: &str) {
    Indexer::index(index, &file(path, source)).unwrap();
}

fn scanner_with(root: &Path, twig: &Arc<TwigIndexer>) -> FileScanner {
    let mut scanner = FileScanner::new(s(root), root.join("scanner.db"), None).unwrap();
    scanner.add_indexer(twig.clone());
    scanner
}

#[test]
fn twig_indexer_uses_parser_through_file_scanner() {
    let dir = tempfile::tempdir().unwrap();
    let template = dir
        .path()
        .join("src/Storefront/Resources/views/storefront/page/example.html.twig");
    write(&template, "{% block page_example %}content{% endblock %}");
    let twig = Arc::new(TwigIndexer::new(dir.path().join("cache"), None).unwrap());
    let scanner = scanner_with(dir.path(), &twig);
    scanner
        .index_files(&CancelToken::new(), &[s(&template)])
        .unwrap();
    let files = twig
        .get_twig_files_by_rel_path("@Storefront/storefront/page/example.html.twig")
        .unwrap();
    assert_eq!(files.len(), 1);
    assert!(files[0].blocks.contains_key("page_example"));
    let hashes = twig.get_twig_block_hashes("page_example").unwrap();
    assert_eq!(hashes.len(), 1);
    assert_eq!(hashes[0].absolute_path, s(&template));
    twig.close().unwrap();
}

#[test]
fn twig_indexer_indexes_templates_without_a_twig_extension() {
    let dir = tempfile::tempdir().unwrap();
    let icon = dir
        .path()
        .join("src/Core/Profiling/Resources/views/Collector/checkmark.svg");
    let asset = dir
        .path()
        .join("src/Core/Profiling/Resources/public/checkmark.svg");
    write(&icon, "<svg></svg>");
    write(&asset, "<svg></svg>");
    let twig = Arc::new(TwigIndexer::new(dir.path().join("cache"), None).unwrap());
    let scanner = scanner_with(dir.path(), &twig);
    scanner
        .index_files(&CancelToken::new(), &[s(&icon), s(&asset)])
        .unwrap();
    let files = twig
        .get_twig_files_by_rel_path("@Profiling/Collector/checkmark.svg")
        .unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, s(&icon));
    assert!(twig.get_twig_file_by_path(&s(&asset)).unwrap().is_none());
    twig.removed_files(&[s(&icon)]).unwrap();
    assert!(
        twig.get_twig_files_by_rel_path("@Profiling/Collector/checkmark.svg")
            .unwrap()
            .is_empty()
    );
    twig.close().unwrap();
}

#[test]
fn twig_indexer_indexes_storefront_dist_through_file_scanner() {
    let dir = tempfile::tempdir().unwrap();
    let dist = dir
        .path()
        .join("src/Storefront/Resources/app/storefront/dist");
    let icon = dist.join("assets/icon/solid/arrow.svg");
    let fragment = dist.join("storefront/fragment.html.twig");
    write(&icon, "<svg></svg>");
    write(&fragment, "{% block fragment %}content{% endblock %}");
    write(
        &dir.path()
            .join("custom/apps/MyApp/Resources/scripts/ping/ping.twig"),
        "ping",
    );
    let twig = Arc::new(TwigIndexer::new(dir.path().join("cache"), None).unwrap());
    let scanner = scanner_with(dir.path(), &twig);
    scanner.index_all(&CancelToken::new()).unwrap();
    let files = twig
        .get_twig_files_by_rel_path("@Storefront/assets/icon/solid/arrow.svg")
        .unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, s(&icon));
    let files = twig
        .get_twig_files_by_rel_path("@Storefront/storefront/fragment.html.twig")
        .unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, s(&fragment));
    for name in twig.get_all_template_files().unwrap() {
        assert!(!name.contains(&s(dir.path())), "{name}");
        assert!(!name.contains("scripts/ping"), "{name}");
    }
    twig.removed_files(&[s(&icon)]).unwrap();
    assert!(
        twig.get_twig_files_by_rel_path("@Storefront/assets/icon/solid/arrow.svg")
            .unwrap()
            .is_empty()
    );
    twig.close().unwrap();
}

#[test]
fn twig_indexer_stores_symfony_template_aliases() {
    let cache = tempfile::tempdir().unwrap();
    let index = TwigIndexer::new(cache.path(), None).unwrap();
    let path = "/project/MyBundle/src/Resources/views/card.html.twig";
    index.index(&file(path, "card")).unwrap();
    for name in [
        "card.html.twig",
        "@Storefront/card.html.twig",
        "@MyBundle/card.html.twig",
    ] {
        let files = index.get_twig_files_by_rel_path(name).unwrap();
        assert_eq!(files.len(), 1, "{name}");
        assert_eq!(files[0].path, path);
    }
    assert_eq!(
        index.get_twig_file_by_path(path).unwrap().unwrap().path,
        path
    );
    index.close().unwrap();
}

#[test]
fn app_script_include_references_stay_local_after_restart_and_removal() {
    let cache = tempfile::tempdir().unwrap();
    let index = TwigIndexer::new(cache.path(), None).unwrap();
    let script = "/project/A/Resources/scripts/cart/main.twig";
    let include = "/project/A/Resources/scripts/include/helpers.twig";
    for app in ["A", "B"] {
        index
            .index(&file(
                &include.replace("/A/", &format!("/{app}/")),
                "{% sw_macro_function load(id) %}{{ id }}{% end_sw_macro_function %}",
            ))
            .unwrap();
        index
            .index(&file(
                &script.replace("/A/", &format!("/{app}/")),
                "{% from 'include/helpers.twig' import load %}{{ load(1) }}",
            ))
            .unwrap();
    }
    index.close().unwrap();
    let index = TwigIndexer::new(cache.path(), None).unwrap();
    assert!(index.get_all_template_files().unwrap().is_empty());
    assert_eq!(
        index.template_files_for_document(script).unwrap(),
        ["include/helpers.twig"]
    );
    let names = index.template_names(include);
    let references = index.get_template_references(&names).unwrap();
    assert_eq!(references.len(), 1);
    assert_eq!(references[0].file_path, script);
    let usages = index.get_macro_usages(&names[0], "load").unwrap();
    assert!(!usages.is_empty());
    assert!(usages.iter().all(|usage| usage.file_path == script));
    assert_eq!(index.find_macro(&names[0], "load").unwrap().len(), 1);
    index.removed_files(&[include.to_owned()]).unwrap();
    assert!(
        index
            .template_files_for_document(script)
            .unwrap()
            .is_empty()
    );
    assert!(index.find_macro(&names[0], "load").unwrap().is_empty());
    index.close().unwrap();
}

#[test]
fn twig_indexer_stores_and_restores_macros_and_usages() {
    let cache = tempfile::tempdir().unwrap();
    let index = TwigIndexer::new(cache.path(), None).unwrap();
    let page = "/project/templates/page.html.twig";
    index
        .index(&file(
            "/project/templates/macros/forms.html.twig",
            "{## Renders a form input. ##}\n{% macro input(## Field name.\nname, value = '') %}{% endmacro %}",
        ))
        .unwrap();
    index
        .index(&file(
            page,
            "{% import 'macros/forms.html.twig' as forms %}\n{{ forms.input('email') }}\n",
        ))
        .unwrap();
    let check = |index: &TwigIndexer| {
        let macros = index.find_macro("macros/forms.html.twig", "input").unwrap();
        assert_eq!(macros.len(), 1);
        assert_eq!(macros[0].signature(), "input(name, value = '')");
        assert_eq!(macros[0].documentation, "Renders a form input.");
        assert_eq!(macros[0].parameters[0].documentation, "Field name.");
        let usages = index
            .get_macro_usages("macros/forms.html.twig", "input")
            .unwrap();
        assert_eq!(usages.len(), 1);
        assert_eq!(usages[0].file_path, page);
    };
    check(&index);
    index.close().unwrap();
    let restored = TwigIndexer::new(cache.path(), None).unwrap();
    check(&restored);
    restored.close().unwrap();
}

#[test]
fn twig_indexer_stores_restores_and_clears_template_references() {
    let cache = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let index = TwigIndexer::new(cache.path(), None).unwrap();
    let target = s(&dir.path().join("a/templates/layout/base.html.twig"));
    let twig_usage = s(&dir.path().join("b/templates/page.html.twig"));
    let php_usage = s(&dir.path().join("c/PageController.php"));
    index
        .index(&file(&target, "{% block body %}{% endblock %}"))
        .unwrap();
    index
        .index(&file(&twig_usage, "{% extends 'layout/base.html.twig' %}"))
        .unwrap();
    index
        .index(&file(
            &php_usage,
            "<?php $this->render('layout/base.html.twig');",
        ))
        .unwrap();
    let paths = |index: &TwigIndexer| -> BTreeSet<String> {
        index
            .get_template_references(&["layout/base.html.twig"])
            .unwrap()
            .into_iter()
            .map(|reference| reference.file_path)
            .collect()
    };
    assert_eq!(
        paths(&index),
        BTreeSet::from([php_usage.clone(), twig_usage.clone()])
    );
    index.close().unwrap();
    let restored = TwigIndexer::new(cache.path(), None).unwrap();
    assert_eq!(paths(&restored).len(), 2);
    restored
        .index(&file(&twig_usage, "no template reference"))
        .unwrap();
    assert_eq!(paths(&restored), BTreeSet::from([php_usage]));
    restored.close().unwrap();
}

#[test]
fn twig_indexer_stores_restores_and_clears_constant_references() {
    let cache = tempfile::tempdir().unwrap();
    let php = php_index(cache.path());
    index_php(
        &php,
        "/project/src/CardSuite.php",
        "<?php\nnamespace App;\nclass CardSuite {\n    public const CLUBS = 'clubs';\n}",
    );
    let index = TwigIndexer::new(cache.path(), None).unwrap();
    index.set_dependencies(Some(php.clone()), None);
    let direct = "/project/templates/direct.html.twig";
    let object = "/project/templates/object.html.twig";
    index
        .index(&file(direct, r"{{ constant('App\\CardSuite::CLUBS') }}"))
        .unwrap();
    index
        .index(&file(
            object,
            "{# @var suite \\App\\CardSuite #}\n{{ constant('CLUBS', suite) }}",
        ))
        .unwrap();
    let target = ConstantReference {
        class: r"App\CardSuite".into(),
        name: "CLUBS".into(),
        ..ConstantReference::default()
    };
    let paths = |index: &TwigIndexer| -> BTreeSet<String> {
        index
            .get_constant_references(&target)
            .unwrap()
            .into_iter()
            .map(|r| r.file_path)
            .collect()
    };
    assert_eq!(
        paths(&index),
        BTreeSet::from([direct.to_owned(), object.to_owned()])
    );
    index.close().unwrap();
    let restored = TwigIndexer::new(cache.path(), None).unwrap();
    restored.set_dependencies(Some(php.clone()), None);
    assert_eq!(paths(&restored).len(), 2);
    restored
        .index(&file(object, "no constant reference"))
        .unwrap();
    assert_eq!(paths(&restored), BTreeSet::from([direct.to_owned()]));
    restored.close().unwrap();
    php.close().unwrap();
}

#[test]
fn twig_indexer_stores_restores_and_clears_php_usages() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let php = php_index(cache.path());
    index_php(
        &php,
        &s(&root.path().join("src/Product.php")),
        "<?php\nnamespace App;\nclass Product {\n    public string $name;\n    public function getNumber(): string { return ''; }\n    public function getFirst(): string { return ''; }\n}\nenum Status { case ACTIVE; }\nnamespace Twig\\Runtime;\nclass LoopContext { public function isFirst(): bool { return false; } }\n",
    );
    let index = TwigIndexer::new(cache.path(), None).unwrap();
    index.set_dependencies(Some(php.clone()), None);
    let property_path = root.path().join("templates/property.html.twig");
    let method_path = root.path().join("templates/method.html.twig");
    let class_path = root.path().join("templates/class.html.twig");
    let loop_path = root.path().join("templates/loop.html.twig");
    for (path, source) in [
        (
            &property_path,
            r"{# @var product \App\Product #} {{ product.name }}",
        ),
        (
            &method_path,
            r"{# @var product \App\Product #} {{ product.number }}",
        ),
        (
            &class_path,
            r"{# @var status \App\Status #} {{ enum('App\\Status') }} {{ status.ACTIVE }}",
        ),
        (
            &loop_path,
            r"{% for item in items %}{{ loop.first }}{% endfor %}",
        ),
    ] {
        write(path, source);
        index.index(&file(&s(path), source)).unwrap();
    }
    let property = PhpUsageReference {
        class: r"App\Product".into(),
        member: "name".into(),
        kind: swlsp_php_semantic::SymbolKind::Property,
        ..PhpUsageReference::default()
    };
    let method = PhpUsageReference {
        class: r"App\Product".into(),
        member: "getNumber".into(),
        kind: swlsp_php_semantic::SymbolKind::Method,
        ..PhpUsageReference::default()
    };
    let class = PhpUsageReference {
        class: r"App\Status".into(),
        ..PhpUsageReference::default()
    };
    let enum_case = PhpUsageReference {
        class: r"App\Status".into(),
        member: "ACTIVE".into(),
        kind: swlsp_php_semantic::SymbolKind::EnumCase,
        ..PhpUsageReference::default()
    };
    let product_first = PhpUsageReference {
        class: r"App\Product".into(),
        member: "getFirst".into(),
        kind: swlsp_php_semantic::SymbolKind::Method,
        ..PhpUsageReference::default()
    };
    let loop_first = PhpUsageReference {
        class: crate::TWIG_LOOP_CONTEXT_CLASS.into(),
        member: "isFirst".into(),
        kind: swlsp_php_semantic::SymbolKind::Method,
        ..PhpUsageReference::default()
    };
    assert_eq!(index.get_php_usage_references(&class).unwrap().len(), 2);
    assert_eq!(index.current_php_usages(&class, || false).unwrap().len(), 2);
    for target in [&property, &method, &enum_case, &loop_first] {
        assert_eq!(
            index.current_php_usages(target, || false).unwrap().len(),
            1,
            "{target:?}"
        );
    }
    assert!(
        index
            .current_php_usages(&product_first, || false)
            .unwrap()
            .is_empty()
    );
    index.close().unwrap();
    let restored = TwigIndexer::new(cache.path(), None).unwrap();
    restored.set_dependencies(Some(php.clone()), None);
    let references = restored.current_php_usages(&method, || false).unwrap();
    assert_eq!(references.len(), 1);
    assert_eq!(references[0].file_path, s(&method_path));
    write(&method_path, "no PHP usage");
    restored
        .index(&file(&s(&method_path), "no PHP usage"))
        .unwrap();
    assert!(
        restored
            .current_php_usages(&method, || false)
            .unwrap()
            .is_empty()
    );
    restored.close().unwrap();
    php.close().unwrap();
}

#[test]
fn scanner_resolves_loop_getters_after_php_publication_and_restores_them() {
    use swlsp_indexer::Store;

    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let model = root.path().join("src/Products.php");
    let view = root.path().join("templates/products.html.twig");
    let other = root.path().join("templates/categories.html.twig");
    write(
        &model,
        r"<?php
namespace App;
/** @implements \IteratorAggregate<string, Product> */
class Products implements \IteratorAggregate {}
class Product { public function getNumber(): string { return ''; } }
class Category { public function getNumber(): string { return ''; } }",
    );
    let source = r"{# @var products \App\Products #}
{% for product in products %}{% set number = product.number %}{% endfor %}";
    write(&view, source);
    // Identical local names in parallel templates must keep their own bindings.
    write(
        &other,
        &source.replace(r"\App\Products", r"\App\Category[]"),
    );
    let method = PhpUsageReference {
        class: r"App\Product".into(),
        member: "getNumber".into(),
        kind: swlsp_php_semantic::SymbolKind::Method,
        ..PhpUsageReference::default()
    };
    for cold in [true, false] {
        let store = Store::open(cache.path().join("indexes.db")).unwrap();
        let php = Arc::new(PhpIndex::open(cache.path(), Some(&store)).unwrap());
        let twig = Arc::new(TwigIndexer::new(cache.path(), Some(&store)).unwrap());
        twig.set_dependencies(Some(php.as_ref().clone()), None);
        let mut scanner = FileScanner::new(
            s(root.path()),
            cache.path().join("scanner.db"),
            Some(store.clone()),
        )
        .unwrap();
        scanner.add_indexer(php.clone());
        scanner.add_indexer(twig.clone());
        scanner.set_worker_count(3);
        let cancel = CancelToken::new();
        scanner
            .index_files(&cancel, &[s(&view), s(&other), s(&model)])
            .unwrap();
        let references = twig.current_php_usages(&method, || false).unwrap();
        assert_eq!(references.len(), 1, "cold={cold}");
        assert_eq!(references[0].file_path, s(&view));
        assert_eq!(&source[references[0].range], "number");
        let category = PhpUsageReference {
            class: r"App\Category".into(),
            ..method.clone()
        };
        let references = twig.current_php_usages(&category, || false).unwrap();
        assert_eq!(references.len(), 1);
        assert_eq!(references[0].file_path, s(&other));
        if !cold {
            write(&view, "no loop");
            scanner.index_files(&cancel, &[s(&view)]).unwrap();
            assert!(
                twig.current_php_usages(&method, || false)
                    .unwrap()
                    .is_empty()
            );
            twig.removed_files(&[s(&other)]).unwrap();
            assert!(
                twig.current_php_usages(&category, || false)
                    .unwrap()
                    .is_empty()
            );
        }
        drop(scanner);
        twig.close().unwrap();
        php.close().unwrap();
        store.close().unwrap();
    }
}

#[test]
fn twig_indexer_stores_restores_and_clears_extension_usages() {
    let cache = tempfile::tempdir().unwrap();
    let index = TwigIndexer::new(cache.path(), None).unwrap();
    let function_path = "/project/templates/function.html.twig";
    index
        .index(&file(function_path, "{{ form_start() }}"))
        .unwrap();
    index
        .index(&file(
            "/project/templates/filter.html.twig",
            "{{ value|trans }}",
        ))
        .unwrap();
    index
        .index(&file(
            "/project/templates/test.html.twig",
            "{% if value is positive %}{% endif %}",
        ))
        .unwrap();
    assert_eq!(
        index
            .get_extension_usages(ExtensionUsageKind::Function, "form_start")
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        index
            .get_extension_usages(ExtensionUsageKind::Filter, "trans")
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        index
            .get_extension_usages(ExtensionUsageKind::Test, "positive")
            .unwrap()
            .len(),
        1
    );
    index.close().unwrap();
    let restored = TwigIndexer::new(cache.path(), None).unwrap();
    assert_eq!(
        restored
            .get_extension_usages(ExtensionUsageKind::Function, "form_start")
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        restored
            .get_extension_usages(ExtensionUsageKind::Test, "positive")
            .unwrap()
            .len(),
        1
    );
    restored
        .index(&file(function_path, "no function usage"))
        .unwrap();
    assert!(
        restored
            .get_extension_usages(ExtensionUsageKind::Function, "form_start")
            .unwrap()
            .is_empty()
    );
    restored.close().unwrap();
}

#[test]
fn globals_in_yaml_cases() {
    let source = "twig:
  globals:
    clock: '@app.clock'
    site_name: 'Storefront'
    retries: 3
when@test:
  twig:
    globals:
      test_mode: true
";
    let root = swlsp_parser_yaml::parse(source).root();
    let globals = globals_in_yaml("/project/config/packages/twig.yaml", &root);
    assert_eq!(globals.len(), 4);
    let by = |name: &str| {
        globals
            .iter()
            .find(|global| global.name == name)
            .unwrap()
            .clone()
    };
    assert_eq!(by("clock").service_id, "app.clock");
    assert_eq!(by("clock").ty, "");
    assert_eq!(by("site_name").ty, "string");
    assert_eq!(by("retries").ty, "int");
    assert_eq!(by("test_mode").ty, "bool");
    assert_eq!(&source[by("clock").range], "clock");
}

#[test]
fn globals_in_php_extension_follow_a_returned_variable() {
    let source = r"<?php
namespace App\Twig;

class StorefrontExtension extends \Twig\Extension\AbstractExtension implements \Twig\Extension\GlobalsInterface
{
    public function getGlobals(): array {
        if (!$this->request) {
            return [];
        }
        $other = ['ignored' => 1];
        $globals = [
            'shopware' => ['dateFormat' => 'c'],
            'context' => $this->context,
        ];
        if ($this->legacy) {
            /** @deprecated use activeRoute */
            $globals['controllerName'] = 'a';
        }
        return $globals;
    }
}
";
    let root = swlsp_parser_php::parse(source).root();
    let mut names: Vec<String> =
        globals_in_php_extension("/project/src/Twig/StorefrontExtension.php", &root, None)
            .into_iter()
            .map(|global| global.name)
            .collect();
    names.sort();
    assert_eq!(names, ["context", "controllerName", "shopware"]);
}

#[test]
fn globals_in_php_extension_cases() {
    let source = r"<?php
namespace App\Twig;
use App\Clock;
use Twig\Extension\AbstractExtension;
final class StorefrontExtension extends AbstractExtension {
    public function getGlobals(): array {
        return [
            'clock' => new Clock(),
            'answer' => 42,
        ];
    }
}";
    let root = swlsp_parser_php::parse(source).root();
    let globals =
        globals_in_php_extension("/project/src/Twig/StorefrontExtension.php", &root, None);
    assert_eq!(globals.len(), 2);
    let by = |name: &str| {
        globals
            .iter()
            .find(|global| global.name == name)
            .unwrap()
            .clone()
    };
    assert_eq!(by("clock").ty, r"App\Clock");
    assert_eq!(by("answer").ty, "int");
    assert_eq!(&source[by("clock").range], "clock");
}

#[test]
fn twig_indexer_resolves_and_restores_typed_globals() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cache = root.join(".cache");
    let php = php_index(&cache);
    struct ClockService;
    impl ServiceProvider for ClockService {
        fn revision(&self) -> u64 {
            1
        }
        fn twig_globals(&self) -> Vec<ContainerGlobal> {
            Vec::new()
        }
        fn service_by_id(&self, id: &str) -> swlsp_indexer::Result<Option<ServiceTarget>> {
            Ok((id == "app.clock").then(|| ServiceTarget {
                class: r"App\Clock".to_owned(),
                alias_target: String::new(),
            }))
        }
        fn services_by_tag(&self, _: &str) -> swlsp_indexer::Result<Vec<String>> {
            Ok(Vec::new())
        }
    }
    let services: Arc<dyn ServiceProvider> = Arc::new(ClockService);
    let first = TwigIndexer::new(&cache, None).unwrap();
    first.set_dependencies(Some(php.clone()), Some(services.clone()));
    let yaml_path = s(&root.join("config/packages/twig.yaml"));
    first
        .index(&file(
            &yaml_path,
            "twig:\n  globals:\n    clock: '@app.clock'\n    title: 'Store'\n",
        ))
        .unwrap();
    let php_path = s(&root.join("src/Twig/StorefrontExtension.php"));
    let php_source = r"<?php
namespace App\Twig;
use App\Feature;
use Twig\Extension\AbstractExtension;
final class StorefrontExtension extends AbstractExtension {
    public function getGlobals(): array {
        return ['feature' => new Feature()];
    }
}";
    index_php(&php, &php_path, php_source);
    first.index(&file(&php_path, php_source)).unwrap();
    let globals = first.get_all_globals().unwrap();
    let by = |name: &str| {
        globals
            .iter()
            .find(|global| global.name == name)
            .unwrap()
            .clone()
    };
    assert_eq!(by("clock").ty, r"App\Clock");
    assert_eq!(by("title").ty, "string");
    assert_eq!(by("feature").ty, r"App\Feature");
    first.close().unwrap();

    let restored = TwigIndexer::new(&cache, None).unwrap();
    restored.set_dependencies(Some(php.clone()), Some(services.clone()));
    assert_eq!(restored.get_all_globals().unwrap(), globals);
    restored
        .index(&file(&yaml_path, "framework:\n  secret: value\n"))
        .unwrap();
    for global in restored.get_all_globals().unwrap() {
        assert!(
            !global.name.eq_ignore_ascii_case("clock")
                && !global.name.eq_ignore_ascii_case("title")
        );
    }
    restored.close().unwrap();
    php.close().unwrap();
}

#[test]
fn render_block_references_support_positional_and_named_arguments() {
    let source = "<?php
$this->renderBlock('page.html.twig', 'content', []);
$this->renderBlockView(
    block: 'sidebar',
    parameters: [],
    view: 'named.html.twig',
);
$this->renderBlock($dynamic, 'ignored', []);
$this->renderBlock('page.html.twig', $dynamic, []);
";
    let references = render_block_references_in_php(&swlsp_parser_php::parse(source).root());
    assert_eq!(references.len(), 2);
    assert_eq!(references[0].template, "page.html.twig");
    assert_eq!(references[0].block, "content");
    assert_eq!(&source[references[0].block_range], "content");
    assert_eq!(references[1].template, "named.html.twig");
    assert_eq!(references[1].block, "sidebar");
}

#[test]
fn get_template_blocks_follows_extends_and_restores_ranges() {
    let cache = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let index = TwigIndexer::new(cache.path(), None).unwrap();
    let base = s(&dir.path().join("templates/base.html.twig"));
    let child = s(&dir.path().join("templates/child.html.twig"));
    index
        .index(&file(&base, "{## Main content. ##}\n{% block content %}{% endblock %}\n{% block sidebar %}{% endblock %}"))
        .unwrap();
    index
        .index(&file(&child, "{% extends 'base.html.twig' %}\n{% block content %}{% endblock %}\n{% block child %}{% endblock %}"))
        .unwrap();
    let blocks = index.get_template_blocks(&["child.html.twig"]).unwrap();
    assert_eq!(blocks.len(), 4);
    let mut names: Vec<&str> = blocks.iter().map(|block| block.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["child", "content", "content", "sidebar"]);
    assert!(blocks.iter().all(|block| !block.range.is_empty()));
    let documented = blocks
        .iter()
        .find(|b| b.file_path == base && b.name == "content")
        .unwrap();
    assert_eq!(documented.documentation, "Main content.");
    assert_eq!(documented.line, 2);
    index.close().unwrap();
    let restored = TwigIndexer::new(cache.path(), None).unwrap();
    assert_eq!(
        restored.get_template_blocks(&["child.html.twig"]).unwrap(),
        blocks
    );
    restored.close().unwrap();
}

#[test]
fn render_event_parameters_are_template_variables() {
    let source = r"<?php
namespace App;

use Shopware\Storefront\Event\StorefrontRenderEvent;

class Subscriber
{
    public function onRender(StorefrontRenderEvent $event): void
    {
        $event->setParameter('themeIconConfig', []);
        $event->setParameter($dynamic, 1);
        $this->other->setParameter('ignored');
    }
}
";
    let root = swlsp_parser_php::parse(source).root();
    let names: Vec<String> =
        crate::global::globals_in_render_subscriber("/project/src/Subscriber.php", &root, None)
            .into_iter()
            .map(|global| global.name)
            .collect();
    assert_eq!(names, ["themeIconConfig"]);
}

#[test]
fn bundle_classes_override_directory_aliases_after_indexing() {
    let cache = tempfile::tempdir().unwrap();
    let php = php_index(&cache.path().join("php"));
    let twig = TwigIndexer::new(cache.path(), None).unwrap();
    twig.set_dependencies(Some(php.clone()), None);
    for (package, class, parent, real, wrong) in [
        (
            "friendsofsymfony/user-bundle",
            "FOSUserBundle",
            "Bundle",
            "FOSUser",
            "User",
        ),
        (
            "shopware/administration",
            "Administration",
            "Bundle",
            "Administration",
            "administration",
        ),
        (
            "acme/odd-bundle/src",
            "BrightToolsBundle",
            "AbstractBundle",
            "BrightTools",
            "Odd",
        ),
        (
            "symfony/web-profiler-bundle",
            "WebProfilerBundle",
            "Bundle",
            "WebProfiler",
            "web-profiler-bundle",
        ),
    ] {
        let root = format!("/project/vendor/{package}");
        let views = root.strip_suffix("/src").unwrap_or(&root);
        let path = format!("{views}/Resources/views/test.html.twig");
        twig.index(&file(&path, "{% macro hello() %}Hi{% endmacro %}"))
            .unwrap();
        let declaration = format!("{root}/{class}.php");
        index_php(
            &php,
            &declaration,
            &format!(
                r"<?php namespace Vendor;
            use Symfony\Component\HttpKernel\Bundle\{parent} as Base;
            class {class} extends Base {{}}"
            ),
        );
        let name = format!("@{real}/test.html.twig");
        let invalid = format!("@{wrong}/test.html.twig");
        let files = twig.get_twig_files_by_rel_path(&name).unwrap();
        assert_eq!(files.len(), 1, "{name}");
        assert_eq!(files[0].path, path);
        assert_eq!(files[0].bundle_name, real);
        assert!(
            twig.get_twig_files_by_rel_path(&invalid)
                .unwrap()
                .is_empty()
        );
        assert_eq!(twig.get_macros(&name).unwrap().len(), 1);
        let names = twig.get_all_template_files().unwrap();
        assert!(names.contains(&name));
        assert!(!names.contains(&invalid));
    }
    php.removed_files(&["/project/vendor/friendsofsymfony/user-bundle/FOSUserBundle.php".into()])
        .unwrap();
    assert!(
        twig.get_twig_files_by_rel_path("@FOSUser/test.html.twig")
            .unwrap()
            .is_empty()
    );
    twig.close().unwrap();
    php.close().unwrap();
}

#[test]
fn bundle_aliases_are_scoped_to_their_own_templates_across_restarts() {
    let cache = tempfile::tempdir().unwrap();
    let open = || {
        let php = php_index(&cache.path().join("php"));
        let twig = TwigIndexer::new(cache.path(), None).unwrap();
        twig.set_dependencies(Some(php.clone()), None);
        (php, twig)
    };
    let (php, twig) = open();
    let first = "/project/vendor/fos/user-bundle/Resources/views/login.html.twig";
    let second = "/project/vendor/other/user-bundle/Resources/views/login.html.twig";
    index_php(
        &php,
        "/project/vendor/fos/user-bundle/FOSUserBundle.php",
        r"<?php class FOSUserBundle extends \Symfony\Component\HttpKernel\Bundle\Bundle {}",
    );
    twig.index(&file(first, "first")).unwrap();
    assert!(
        !twig
            .get_all_template_files()
            .unwrap()
            .contains(&"@User/login.html.twig".into())
    );
    twig.index(&file(second, "second")).unwrap();
    assert!(
        twig.get_all_template_files()
            .unwrap()
            .contains(&"@User/login.html.twig".into())
    );
    twig.close().unwrap();
    php.close().unwrap();

    let (php, twig) = open();
    for (name, path) in [
        ("@FOSUser/login.html.twig", first),
        ("@User/login.html.twig", second),
        ("FOSUser::login.html.twig", first),
    ] {
        let files = twig.get_twig_files_by_rel_path(name).unwrap();
        assert_eq!(files.len(), 1, "{name}");
        assert_eq!(files[0].path, path);
    }
    twig.removed_files(&[first.into()]).unwrap();
    assert!(
        twig.get_twig_files_by_rel_path("@FOSUser/login.html.twig")
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        twig.get_twig_files_by_rel_path("@User/login.html.twig")
            .unwrap()
            .len(),
        1
    );
    twig.close().unwrap();
    php.close().unwrap();
}

#[test]
fn shopware_dist_and_symfony_views_use_their_registered_names() {
    let cache = tempfile::tempdir().unwrap();
    let php = php_index(&cache.path().join("php"));
    let twig = TwigIndexer::new(cache.path(), None).unwrap();
    twig.set_dependencies(Some(php.clone()), None);
    index_php(
        &php,
        "/project/custom/plugins/ExampleBundle/src/ExampleBundle.php",
        r"<?php class ExampleBundle extends \Shopware\Core\Framework\Plugin {}",
    );
    index_php(
        &php,
        "/project/vendor/acme/latest-bundle/src/NewerBundle.php",
        r"<?php class NewerBundle extends \Symfony\Component\HttpKernel\Bundle\AbstractBundle {}",
    );
    for path in [
        "/project/custom/plugins/ExampleBundle/src/Resources/views/card.html.twig",
        "/project/custom/plugins/ExampleBundle/src/Resources/app/storefront/dist/icon.svg",
        "/project/vendor/acme/latest-bundle/templates/view.html.twig",
        "/project/vendor/acme/latest-bundle/src/Resources/views/wrong.html.twig",
    ] {
        twig.index(&file(path, "content")).unwrap();
    }
    let check = |name: &str, expected: usize| {
        assert_eq!(
            twig.get_twig_files_by_rel_path(name).unwrap().len(),
            expected,
            "{name}"
        );
        assert_eq!(
            twig.get_all_template_files()
                .unwrap()
                .iter()
                .any(|item| item == name),
            expected != 0,
            "{name}"
        );
    };
    check("@ExampleBundle/card.html.twig", 1);
    check("@Example/card.html.twig", 1);
    check("@ExampleBundle/icon.svg", 1);
    check("@Example/icon.svg", 0);
    check("@Newer/view.html.twig", 1);
    check("@Newer/wrong.html.twig", 0);
    check("@Latest/wrong.html.twig", 0);
    let preferred = "/project/vendor/acme/latest-bundle/Resources/views/preferred.html.twig";
    twig.index(&file(preferred, "first")).unwrap();
    check("@Newer/view.html.twig", 0);
    check("@Newer/preferred.html.twig", 1);
    twig.removed_files(&[preferred.into()]).unwrap();
    check("@Newer/view.html.twig", 1);
    twig.close().unwrap();
    php.close().unwrap();
}

#[test]
fn bundle_changes_refresh_only_template_symbols() {
    use swlsp_indexer::{Store, WorkspaceSymbolCatalog};
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let package = root.path().join("packages/user-bundle");
    let view = package.join("Resources/views/login.html.twig");
    let class = package.join("FOSUserBundle.php");
    write(&view, "{% block login_form %}Login{% endblock %}");
    let store = Store::open(cache.path().join("indexes.db")).unwrap();
    let catalog = Arc::new(WorkspaceSymbolCatalog::new(&store).unwrap());
    let php = Arc::new(PhpIndex::open(cache.path(), Some(&store)).unwrap());
    let twig = Arc::new(TwigIndexer::new(cache.path(), Some(&store)).unwrap());
    twig.set_dependencies(Some(php.as_ref().clone()), None);
    let mut scanner = FileScanner::new(
        s(root.path()),
        cache.path().join("scanner.db"),
        Some(store.clone()),
    )
    .unwrap();
    scanner.set_workspace_symbol_catalog(catalog.clone());
    scanner.add_indexer(php.clone());
    scanner.add_indexer(twig.clone());
    let cancel = CancelToken::new();
    let check = |name: &str| {
        let symbols = catalog.query("login", 100).unwrap();
        let aliases: Vec<_> = symbols
            .iter()
            .filter(|symbol| {
                symbol.name.starts_with('@')
                    && !symbol.name.starts_with("@Storefront/")
                    && !symbol.name.contains("Bundle/")
            })
            .map(|symbol| &symbol.name)
            .collect();
        assert_eq!(aliases, [&format!("@{name}/login.html.twig")]);
        assert!(symbols.iter().any(|symbol| symbol.name == "login_form"));
        assert_eq!(
            twig.get_twig_files_by_rel_path(&format!("@{name}/login.html.twig"))
                .unwrap()
                .len(),
            1
        );
    };
    scanner.index_files(&cancel, &[s(&view)]).unwrap();
    check("User");
    for name in ["FOSUser", "UpdatedUser"] {
        write(
            &class,
            &format!(
                r"<?php class {name}Bundle extends \Symfony\Component\HttpKernel\Bundle\Bundle {{}}"
            ),
        );
        scanner.index_files(&cancel, &[s(&class)]).unwrap();
        check(name);
    }
    // Editing the template body preserves bundle-derived template symbols
    // while updating blocks inside the same file.
    write(&view, "{% block login_form_v2 %}Login v2{% endblock %}");
    scanner.index_files(&cancel, &[s(&view)]).unwrap();
    let symbols = catalog.query("login", 100).unwrap();
    assert!(
        symbols
            .iter()
            .any(|symbol| symbol.name == "@UpdatedUser/login.html.twig")
    );
    assert!(
        !symbols
            .iter()
            .any(|symbol| symbol.name == "@User/login.html.twig")
    );
    assert!(symbols.iter().any(|symbol| symbol.name == "login_form_v2"));

    // Direct PHP mutations outside refresh_workspace_symbols must not be
    // masked by a stale published cache.
    index_php(
        &php,
        &s(&class),
        r"<?php class LiveBundle extends \Symfony\Component\HttpKernel\Bundle\Bundle {}",
    );
    assert_eq!(
        twig.get_twig_files_by_rel_path("@Live/login.html.twig")
            .unwrap()
            .len(),
        1
    );
    assert!(
        twig.get_twig_files_by_rel_path("@UpdatedUser/login.html.twig")
            .unwrap()
            .is_empty()
    );

    scanner.remove_files(&cancel, &[s(&class)]).unwrap();
    let check_user = || {
        let symbols = catalog.query("login", 100).unwrap();
        let aliases: Vec<_> = symbols
            .iter()
            .filter(|symbol| {
                symbol.name.starts_with('@')
                    && !symbol.name.starts_with("@Storefront/")
                    && !symbol.name.contains("Bundle/")
            })
            .map(|symbol| &symbol.name)
            .collect();
        assert_eq!(aliases, ["@User/login.html.twig"]);
        assert_eq!(
            twig.get_twig_files_by_rel_path("@User/login.html.twig")
                .unwrap()
                .len(),
            1
        );
    };
    check_user();
    scanner.close().unwrap();
    twig.close().unwrap();
    php.close().unwrap();
    store.close().unwrap();
}

#[test]
fn instanceof_guards_select_the_persisted_constant_receiver() {
    let cache = tempfile::tempdir().unwrap();
    let php = php_index(cache.path());
    index_php(
        &php,
        "/project/src/Types.php",
        r"<?php namespace App;
        class First { public const LABEL = 'first'; }
        class Second { public const LABEL = 'second'; }",
    );
    let open = || {
        let twig = TwigIndexer::new(cache.path(), None).unwrap();
        twig.set_dependencies(Some(php.clone()), None);
        twig
    };
    let path = "/project/templates/card.html.twig";
    let source = r"{# @var value \App\First|\App\Second #}
        {% if value is instanceof('App\\First') %}
          {{ constant('LABEL', value) }}
        {% endif %}";
    let count = |twig: &TwigIndexer, class: &str| {
        twig.get_constant_references(&ConstantReference {
            class: class.into(),
            name: "LABEL".into(),
            ..Default::default()
        })
        .unwrap()
        .len()
    };
    let twig = open();
    twig.index(&file(path, source)).unwrap();
    assert_eq!(count(&twig, r"App\First"), 1);
    assert_eq!(count(&twig, r"App\Second"), 0);
    twig.close().unwrap();
    let twig = open();
    assert_eq!(count(&twig, r"App\First"), 1);
    assert_eq!(count(&twig, r"App\Second"), 0);
    twig.index(&file(
        path,
        &source.replace("is instanceof", "is not instanceof"),
    ))
    .unwrap();
    assert_eq!(count(&twig, r"App\First"), 0);
    assert_eq!(count(&twig, r"App\Second"), 1);
    twig.removed_files(&[path.to_owned()]).unwrap();
    assert_eq!(count(&twig, r"App\Second"), 0);
    twig.close().unwrap();
    php.close().unwrap();
}

#[test]
fn member_cache_shares_only_lookups_from_the_same_php_snapshot() {
    use swlsp_php_types::Type;
    let dir = tempfile::tempdir().unwrap();
    let php = php_index(dir.path());
    let twig = TwigIndexer::new(dir.path(), None).unwrap();
    let path = "/project/src/Item.php";
    let item = Type::named("Item", vec![]);
    let resolve = || PhpAccessResolver::new(Some(&php), Some(&twig));
    let get = || resolve().php_members(&item, "name");
    assert!(get().members.is_empty());
    index_php(&php, path, "<?php class Item { public string $name; }");
    let old = resolve();
    let name = old.php_members(&item, "name");
    assert_eq!(name.members.len(), 1);
    assert!(Arc::ptr_eq(&name, &get()));
    assert!(!Arc::ptr_eq(&name, &old.php_members(&item, "NAME")));
    assert_eq!(old.attribute_type(&item, "name").text(), "string");

    index_php(&php, path, "<?php class Item { public int $name; }");
    assert_eq!(resolve().attribute_type(&item, "name").text(), "int");
    assert_eq!(old.attribute_type(&item, "name").text(), "string");
    assert_eq!(resolve().attribute_type(&item, "name").text(), "int");
    php.removed_files(&[path.into()]).unwrap();
    assert!(get().members.is_empty());
    twig.close().unwrap();
    php.close().unwrap();
}

#[test]
fn app_script_templates_are_isolated_from_storefront_and_other_apps() {
    let cache = tempfile::tempdir().unwrap();
    let twig = TwigIndexer::new(cache.path(), None).unwrap();
    let storefront =
        "/project/vendor/shopware/storefront/Resources/views/storefront/base.html.twig";
    let app_include = "/project/custom/apps/AppA/Resources/scripts/include/helpers.twig";
    let app_script = "/project/custom/apps/AppA/Resources/scripts/cart/main.twig";
    let other_app_include = "/project/custom/apps/AppB/Resources/scripts/include/helpers.twig";
    for (path, content) in [
        (storefront, "{% macro base_macro() %}ok{% endmacro %}"),
        (
            app_include,
            "{% sw_macro_function helper() %}{% return 'ok' %}{% end_sw_macro_function %}",
        ),
        (other_app_include, "{% macro secret() %}x{% endmacro %}"),
    ] {
        twig.index(&file(path, content)).unwrap();
    }
    // Own app include resolves.
    let found = twig
        .get_twig_files_from(app_script, None, "include/helpers.twig")
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, app_include);
    // Storefront templates and traversal paths do not leak into app scripts.
    assert!(
        twig.get_twig_files_from(app_script, None, "@Storefront/storefront/base.html.twig")
            .unwrap()
            .is_empty()
    );
    assert!(
        twig.get_twig_files_from(app_script, None, "include/../cart/main.twig")
            .unwrap()
            .is_empty()
    );
    // Non-script templates cannot address internal script:// keys.
    let internal_key = format!("script://{app_include}");
    assert!(
        twig.get_twig_files_from(storefront, None, &internal_key)
            .unwrap()
            .is_empty()
    );
    assert!(
        twig.get_twig_files_for_reference(None, &internal_key)
            .unwrap()
            .is_empty()
    );
    // Script macro imports ignore Storefront targets.
    let parsed = swlsp_parser_twig::parse(
        "{% import '@Storefront/storefront/base.html.twig' as base %}{{ base.base_macro() }}",
    );
    let refs = crate::macro_references_in_document(app_script, &parsed.root());
    assert!(refs.iter().all(|r| r.templates.is_empty()));
    assert!(crate::twig_template_references(app_script, &parsed.root()).is_empty());
    twig.close().unwrap();
}

#[test]
fn app_script_response_views_share_public_references_across_restart_and_edits() {
    let cache = tempfile::tempdir().unwrap();
    let script = "/project/A/Resources/scripts/storefront-demo/main.twig";
    let view = "@A/card.html.twig";
    let source = "{% import 'include/shared.twig' as helper %}\n{% set r = services.response.render(parameters: {title:'skip.twig'}, view: '@A/card.html.twig') %}";
    let index = TwigIndexer::new(cache.path(), None).unwrap();
    index.index(&file(script, source)).unwrap();
    assert!(index.get_template_references(&[view]).unwrap().is_empty());
    let scripts = Arc::new(swlsp_appscript::Index::new(cache.path(), None).unwrap());
    index.set_app_scripts(scripts.clone());
    index.index(&file(script, source)).unwrap();
    index.close().unwrap();

    let index = TwigIndexer::new(cache.path(), None).unwrap();
    index.set_app_scripts(scripts.clone());
    let refs = index.get_template_references(&[view]).unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].kind, TemplateReferenceKind::Render);
    assert_eq!(
        index
            .get_template_references(&["@Storefront/card.html.twig", view])
            .unwrap(),
        refs
    );
    assert_eq!(&source[refs[0].range], view);
    assert!(
        index
            .get_template_references(&["skip.twig", "include/shared.twig"])
            .unwrap()
            .is_empty()
    );
    let other = file(script, "{{ services.response.render('other.twig') }}");
    index.set_open_template(script, other.syntax_tree());
    assert!(
        index
            .caller_references(&[view.to_owned()], true)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        index
            .caller_references(&["other.twig".to_owned()], true)
            .unwrap()
            .len(),
        1
    );
    index.set_open_template(script, None);
    assert_eq!(
        index.caller_references(&[view.to_owned()], true).unwrap(),
        refs
    );
    index.index(&other).unwrap();
    assert!(index.get_template_references(&[view]).unwrap().is_empty());
    index.removed_files(&[script.to_owned()]).unwrap();
    assert!(
        index
            .get_template_references(&["other.twig"])
            .unwrap()
            .is_empty()
    );
    index.close().unwrap();
    scripts.close().unwrap();
}

#[test]
fn struct_extensions_follow_updates_and_removals() {
    let dir = tempfile::tempdir().unwrap();
    let php = php_index(&dir.path().join("php"));
    let twig = TwigIndexer::new(dir.path(), None).unwrap();
    twig.set_dependencies(Some(php), None);
    let names = || -> Vec<String> {
        twig.all_struct_extensions()
            .into_iter()
            .map(|extension| extension.name)
            .collect()
    };
    let template = "/project/templates/page.html.twig";
    let class = "/project/src/Subscriber.php";
    let source = "{% do page.addArrayExtension('one', {a: 1}) %}{% do page.addExtension(name, x) %}
        {% verbatim %}{% do page.addExtension('raw', x) %}{% endverbatim %}";
    twig.index(&file(template, source)).unwrap();
    twig.index(&file(
        class,
        "<?php class A { function b($page) { $page->addExtension('two', new B()); } }",
    ))
    .unwrap();
    assert_eq!(names(), ["one", "two"]);
    twig.index(&file(template, "{% do page.addExtension('three', x) %}"))
        .unwrap();
    twig.index(&file(class, "<?php class A {}")).unwrap();
    assert_eq!(names(), ["three"]);
    twig.removed_files(&[template.to_owned()]).unwrap();
    assert!(names().is_empty());
    twig.close().unwrap();
}
