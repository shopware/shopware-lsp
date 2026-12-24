use std::sync::Arc;

use swlsp_indexer::{CancelToken, FileScanner, Indexer, ParsedFile, Store, TransactionalRemover};

use crate::ServiceIndex;

#[test]
fn scanner_prepared_indexing_matches_direct_indexing() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root_path = root.path().to_str().unwrap();
    let files = [
        (
            "config/services.yaml",
            "parameters:\n  app.locale: en\nservices:\n  _defaults:\n    autowire: true\n  App\\:\n    resource: '../src/'\n  app.mailer:\n    class: App\\Mailer\n    tags: [app.transport]\n",
        ),
        (
            "config/services.xml",
            "<container>\n  <parameters>\n    <parameter key=\"app.timeout\">30</parameter>\n  </parameters>\n  <services>\n    <service id=\"app.logger\" class=\"App\\Logger\"/>\n  </services>\n</container>\n",
        ),
        (
            "config/services.php",
            "<?php\nuse Symfony\\Component\\DependencyInjection\\Loader\\Configurator\\ContainerConfigurator;\nreturn static function (ContainerConfigurator $container): void {\n    $container->parameters()->set('app.retries', 3);\n    $services = $container->services();\n    $services->set('app.cache', App\\Cache::class);\n};\n",
        ),
    ];
    let mut paths = Vec::new();
    for (relative, source) in files {
        let path = root.path().join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, source).unwrap();
        paths.push((
            swlsp_uriutil::filepath::from_slash(path.to_str().unwrap()),
            source,
        ));
    }

    let store = Store::open(cache.path().join("indexes.db")).unwrap();
    let scanned =
        Arc::new(ServiceIndex::new(root_path, cache.path().join("scanned"), Some(&store)).unwrap());
    let mut scanner = FileScanner::new(
        root_path,
        cache.path().join("scanner.db"),
        Some(store.clone()),
    )
    .unwrap();
    scanner.add_indexer(scanned.clone());
    scanner.index_all(&CancelToken::new()).unwrap();
    scanner.close().unwrap();

    let direct = ServiceIndex::new(root_path, cache.path().join("direct"), None).unwrap();
    for (path, source) in &paths {
        direct
            .index(&ParsedFile::new(path.as_str(), source.as_bytes().to_vec()))
            .unwrap();
    }

    let services = |index: &ServiceIndex| {
        let mut services = index.get_all_service_definitions().unwrap();
        services.sort_by(|left, right| (&left.id, &left.path).cmp(&(&right.id, &right.path)));
        services
    };
    let scanned_services = services(&scanned);
    for id in ["app.mailer", "app.logger", "app.cache"] {
        assert!(
            scanned_services.iter().any(|service| service.id == id),
            "service {id:?} not found in {scanned_services:#?}"
        );
    }
    assert_eq!(scanned_services, services(&direct));
    for index in [scanned.as_ref(), &direct] {
        assert_eq!(index.get_all_tags().unwrap(), ["app.transport"]);
        assert_eq!(
            index.get_services_by_tag("app.transport").unwrap(),
            ["app.mailer"]
        );
    }
    assert_eq!(
        scanned.get_all_parameters().unwrap(),
        direct.get_all_parameters().unwrap()
    );
    assert_eq!(scanned.get_all_parameters().unwrap().len(), 3);
    let mut scanned_prototypes = scanned.prototypes.get_all_values().unwrap();
    let mut direct_prototypes = direct.prototypes.get_all_values().unwrap();
    scanned_prototypes.sort_by(|left, right| left.namespace.cmp(&right.namespace));
    direct_prototypes.sort_by(|left, right| left.namespace.cmp(&right.namespace));
    assert_eq!(scanned_prototypes.len(), 1);
    assert_eq!(scanned_prototypes, direct_prototypes);

    direct.close().unwrap();
    scanned.close().unwrap();
    store.close().unwrap();
}

#[test]
fn tags_survive_restart_and_follow_the_last_definition_in_each_file() {
    let cache = tempfile::tempdir().unwrap();
    let open = || ServiceIndex::new("/project", cache.path(), None).unwrap();
    let index = open();
    let xml = "/project/config/services.xml";
    let yaml = "/project/config/other.yaml";
    let file = |path: &str, source: &str| ParsedFile::new(path, source.as_bytes().to_vec());
    index
        .index(&file(
            xml,
            r#"<container><services>
        <service id="z"><tag name="old"/></service>
        <service id="z"><tag name="shared"/><tag name="xml"/></service>
        <service id="untagged"/>
    </services></container>"#,
        ))
        .unwrap();
    index
        .index(&file(
            yaml,
            "services:\n  a:\n    tags: [shared, yaml]\n  z:\n    tags: [shared]\n",
        ))
        .unwrap();
    assert_eq!(index.get_all_tags().unwrap(), ["shared", "xml", "yaml"]);
    assert_eq!(index.get_services_by_tag("shared").unwrap(), ["a", "z"]);
    assert!(index.get_services_by_tag("old").unwrap().is_empty());
    index.close().unwrap();

    let index = open();
    assert_eq!(index.get_all_tags().unwrap(), ["shared", "xml", "yaml"]);
    assert_eq!(index.get_services_by_tag("shared").unwrap(), ["a", "z"]);
    assert!(index.get_services_by_tag("Shared").unwrap().is_empty());
    index
        .index(&file(yaml, "services:\n  a:\n    tags: [new]\n"))
        .unwrap();
    assert_eq!(index.get_services_by_tag("shared").unwrap(), ["z"]);
    assert!(index.get_services_by_tag("yaml").unwrap().is_empty());
    assert_eq!(index.get_services_by_tag("new").unwrap(), ["a"]);
    index
        .index(&file(
            xml,
            r#"<container><services><service id="z"/></services></container>"#,
        ))
        .unwrap();
    assert_eq!(index.get_all_tags().unwrap(), ["new"]);
    index.clear().unwrap();
    assert!(index.get_all_tags().unwrap().is_empty());
    assert!(index.get_services_by_tag("new").unwrap().is_empty());
    index.close().unwrap();
}

#[test]
fn service_removal_is_visible_to_readers_only_after_commit() {
    let cache = tempfile::tempdir().unwrap();
    let store = Store::open(cache.path().join("indexes.db")).unwrap();
    let index = ServiceIndex::new("/project", cache.path(), Some(&store)).unwrap();
    let path = "/project/config/services.yaml".to_owned();
    index
        .index(&ParsedFile::new(
            path.clone(),
            b"services:\n  app.example:\n    class: App\\Example\n    tags: [app.tag]\n".to_vec(),
        ))
        .unwrap();
    let members = || index.get_services_by_tag("app.tag").unwrap();
    let by_type = || index.get_services_by_type(r"App\Example").unwrap();
    let revision = index.revision();
    for commit in [false, true] {
        let mutation = store.begin_mutation(&CancelToken::new()).unwrap();
        index
            .removed_files_in(std::slice::from_ref(&path), &mutation)
            .unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                assert_eq!(members(), ["app.example"]);
                assert_eq!(index.get_all_tags().unwrap(), ["app.tag"]);
                // A lookup while the writer is active must not cache the old
                // definitions under the next committed revision.
                assert_eq!(by_type()[0].id, "app.example");
                assert_eq!(index.revision(), revision);
            });
        });
        if commit {
            mutation.commit().unwrap();
        } else {
            mutation.rollback().unwrap();
            assert_eq!(index.revision(), revision);
            assert_eq!(members(), ["app.example"]);
        }
    }
    assert_ne!(index.revision(), revision);
    assert!(by_type().is_empty());
    assert!(members().is_empty());
    assert!(index.get_all_tags().unwrap().is_empty());
    index.close().unwrap();
    store.close().unwrap();
}
