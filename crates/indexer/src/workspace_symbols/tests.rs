use super::*;
use crate::{FileScanner, Indexer};
use std::sync::Arc;
use swlsp_store::*;
use swlsp_syntax::TextRange;

fn store() -> (tempfile::TempDir, Store) {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path().join("indexes.db")).unwrap();
    (directory, store)
}

fn symbol(name: &str, kind: WorkspaceSymbolKind, priority: i32) -> WorkspaceSymbol {
    WorkspaceSymbol {
        name: name.into(),
        kind,
        priority,
        ..WorkspaceSymbol::default()
    }
}

#[test]
fn query_and_priority() {
    let (_directory, store) = store();
    let catalog = WorkspaceSymbolCatalog::new(&store).unwrap();
    let cancel = CancelToken::new();
    catalog
        .replace_files(
            &cancel,
            &[
                WorkspaceSymbolDocument {
                    path: "/project/SystemConfigService.php".into(),
                    symbols: vec![
                        WorkspaceSymbol {
                            aliases: vec![r"Shopware\Core\SystemConfig\SystemConfigService".into()],
                            ..symbol(
                                "SystemConfigService",
                                WorkspaceSymbolKind::CLASS,
                                WORKSPACE_SYMBOL_PRIORITY_PHP_TYPE,
                            )
                        },
                        WorkspaceSymbol {
                            container_name: "Fixture".into(),
                            ..symbol(
                                "SystemConfigService",
                                WorkspaceSymbolKind::METHOD,
                                WORKSPACE_SYMBOL_PRIORITY_PHP_MEMBER,
                            )
                        },
                    ],
                },
                WorkspaceSymbolDocument {
                    path: "/project/services.xml".into(),
                    symbols: vec![WorkspaceSymbol {
                        aliases: vec!["SystemConfigService".into()],
                        ..symbol(
                            "Shopware_SystemConfigService",
                            WorkspaceSymbolKind::OBJECT,
                            WORKSPACE_SYMBOL_PRIORITY_FRAMEWORK,
                        )
                    }],
                },
                WorkspaceSymbolDocument {
                    path: "/project/Unrelated.php".into(),
                    symbols: vec![WorkspaceSymbol {
                        container_name: "Config Service".into(),
                        ..symbol(
                            "testSystem",
                            WorkspaceSymbolKind::METHOD,
                            WORKSPACE_SYMBOL_PRIORITY_PHP_MEMBER,
                        )
                    }],
                },
            ],
        )
        .unwrap();

    let results = catalog.query("SystemConfigService", 20).unwrap();
    let kinds: Vec<_> = results.iter().map(|symbol| symbol.kind).collect();
    assert_eq!(
        kinds,
        [
            WorkspaceSymbolKind::CLASS,
            WorkspaceSymbolKind::OBJECT,
            WorkspaceSymbolKind::METHOD
        ]
    );
    assert_eq!(results[0].path, "/project/SystemConfigService.php");
    assert_eq!(
        results[0].aliases,
        [r"Shopware\Core\SystemConfig\SystemConfigService"]
    );

    let results = catalog.query("ConfigService", 20).unwrap();
    assert_eq!(results[0].name, "SystemConfigService");
    store.close().unwrap();
}

#[test]
fn excludes_domains_in_sql_query() {
    let (_directory, store) = store();
    let catalog = WorkspaceSymbolCatalog::new(&store).unwrap();
    catalog
        .replace_files(
            &CancelToken::new(),
            &[WorkspaceSymbolDocument {
                path: "/project/Symbols.php".into(),
                symbols: vec![
                    WorkspaceSymbol {
                        domain: "php".into(),
                        ..symbol("ProductRepository", WorkspaceSymbolKind::CLASS, 0)
                    },
                    WorkspaceSymbol {
                        domain: "symfony.service".into(),
                        ..symbol("ProductRepository", WorkspaceSymbolKind::OBJECT, 0)
                    },
                ],
            }],
        )
        .unwrap();
    let options = WorkspaceSymbolQueryOptions {
        excluded_domains: vec!["php".into(), "php".into(), " ".into()],
    };
    for query in ["", "ProductRepository"] {
        let results = catalog.query_with_options(query, 20, &options).unwrap();
        assert_eq!(results.len(), 1, "{query}");
        assert_eq!(results[0].domain, "symfony.service");
    }
    store.close().unwrap();
}

#[test]
fn replace_delete_and_read_only() {
    let (directory, store) = store();
    let catalog = WorkspaceSymbolCatalog::new(&store).unwrap();
    let cancel = CancelToken::new();
    for name in ["BeforeReplacement", "AfterReplacement"] {
        catalog
            .replace_files(
                &cancel,
                &[WorkspaceSymbolDocument {
                    path: "/project/Fixture.php".into(),
                    symbols: vec![symbol(
                        name,
                        WorkspaceSymbolKind::CLASS,
                        WORKSPACE_SYMBOL_PRIORITY_PHP_TYPE,
                    )],
                }],
            )
            .unwrap();
    }
    catalog.set_ready(&cancel, true).unwrap();
    assert!(catalog.query("Before", 20).unwrap().is_empty());
    assert_eq!(catalog.query("After", 20).unwrap().len(), 1);
    catalog
        .delete_files(&cancel, &["/project/Other.php".to_owned()])
        .unwrap();
    assert_eq!(catalog.query("After", 20).unwrap().len(), 1);
    store.close().unwrap();

    let read_only =
        WorkspaceSymbolCatalog::open_read_only(directory.path().join("indexes.db")).unwrap();
    assert!(read_only.ready().unwrap());
    assert_eq!(read_only.query("After", 20).unwrap().len(), 1);
    assert!(read_only.set_ready(&cancel, false).is_err());
    read_only.close().unwrap();
    assert!(read_only.query("After", 20).is_err());

    let empty = directory.path().join("empty.db");
    rusqlite::Connection::open(&empty).unwrap();
    assert!(WorkspaceSymbolCatalog::open_read_only(&empty).is_err());
}

#[test]
fn bulk_insert_preserves_fts_doc_ids() {
    let (_directory, store) = store();
    let catalog = WorkspaceSymbolCatalog::new(&store).unwrap();
    let symbols: Vec<_> = (0..161)
        .map(|index| {
            symbol(
                &format!("BulkSymbol{index:03}"),
                WorkspaceSymbolKind::CLASS,
                WORKSPACE_SYMBOL_PRIORITY_PHP_TYPE,
            )
        })
        .collect();
    catalog
        .replace_files(
            &CancelToken::new(),
            &[WorkspaceSymbolDocument {
                path: "/project/Bulk.php".into(),
                symbols,
            }],
        )
        .unwrap();
    let result = catalog.query("BulkSymbol160", 20).unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].name, "BulkSymbol160");
    store.close().unwrap();
}

#[test]
fn bulk_population_defers_and_rebuilds_fts() {
    let (_directory, store) = store();
    let catalog = WorkspaceSymbolCatalog::new(&store).unwrap();
    let cancel = CancelToken::new();
    catalog.begin_bulk_population();
    catalog
        .replace_files(
            &cancel,
            &[WorkspaceSymbolDocument {
                path: "/project/Deferred.php".into(),
                symbols: vec![symbol("DeferredSymbol", WorkspaceSymbolKind::CLASS, 0)],
            }],
        )
        .unwrap();
    assert!(catalog.query("DeferredSymbol", 20).unwrap().is_empty());
    catalog.end_bulk_population(&cancel).unwrap();
    assert_eq!(catalog.query("DeferredSymbol", 20).unwrap().len(), 1);
    store.close().unwrap();
}

fn has_priority_index(store: &Store) -> bool {
    store
        .read(|connection| {
            Ok(connection.query_row(
                "SELECT EXISTS (SELECT 1 FROM sqlite_master
                 WHERE type = 'index' AND name = 'idx_workspace_symbols_priority')",
                [],
                |row| row.get(0),
            )?)
        })
        .unwrap()
}

#[test]
fn populating_an_empty_catalog_defers_the_priority_index() {
    let (_directory, store) = store();
    let catalog = WorkspaceSymbolCatalog::new(&store).unwrap();
    let cancel = CancelToken::new();
    let document = |path: &str, name: &str| WorkspaceSymbolDocument {
        path: path.into(),
        symbols: vec![symbol(name, WorkspaceSymbolKind::CLASS, 0)],
    };
    assert!(has_priority_index(&store));

    catalog.begin_bulk_population();
    assert!(!has_priority_index(&store));
    catalog
        .replace_files(&cancel, &[document("/project/First.php", "First")])
        .unwrap();
    catalog.end_bulk_population(&cancel).unwrap();
    assert!(has_priority_index(&store));
    assert_eq!(catalog.query("First", 20).unwrap().len(), 1);

    // A populated catalog keeps the index: a warm run changes few rows.
    catalog.begin_bulk_population();
    assert!(has_priority_index(&store));
    catalog
        .replace_files(&cancel, &[document("/project/Second.php", "Second")])
        .unwrap();
    catalog.end_bulk_population(&cancel).unwrap();
    assert_eq!(catalog.query("Second", 20).unwrap().len(), 1);
    store.close().unwrap();
}

#[test]
fn an_interrupted_cold_population_gets_its_priority_index_back() {
    let (_directory, store) = store();
    let catalog = WorkspaceSymbolCatalog::new(&store).unwrap();
    catalog.begin_bulk_population();
    assert!(!has_priority_index(&store));
    // The process ends before `end_bulk_population`; the next one reopens.
    drop(catalog);
    let reopened = WorkspaceSymbolCatalog::new(&store).unwrap();
    assert!(has_priority_index(&store));
    drop(reopened);
    store.close().unwrap();
}

#[test]
fn an_empty_bulk_population_restores_the_priority_index() {
    let (_directory, store) = store();
    let catalog = WorkspaceSymbolCatalog::new(&store).unwrap();
    catalog.begin_bulk_population();
    catalog.end_bulk_population(&CancelToken::new()).unwrap();
    assert!(has_priority_index(&store));
    store.close().unwrap();
}

#[test]
fn index_text_normalization() {
    let symbol = WorkspaceSymbol {
        name: "SystemConfigServiceFactory42".into(),
        container_name: r"Shopware\\Core\\System\\SystemConfigService".into(),
        aliases: vec![
            r"Shopware\\Core\\System\\SystemConfig\\SystemConfigServiceFactory42".into(),
            "system-config-service-factory-42".into(),
        ],
        ..WorkspaceSymbol::default()
    };
    assert_eq!(
        workspace_symbol_index_text(&symbol),
        "system config service factory 42 systemconfigservicefactory42 configservicefactory42 servicefactory42 factory42 systemconfigservice configservice"
    );
    assert_eq!(
        workspace_symbol_leaf_name("Vendor·RésuméÜber"),
        "RésuméÜber"
    );
    assert_eq!(
        workspace_symbol_leaf_name("Vendor·RésuméÜber/"),
        "RésuméÜber"
    );
    assert_eq!(workspace_symbol_leaf_name(r"\\"), r"\\");
    assert_eq!(
        workspace_symbol_search_text(&["XMLHttpRequest2", "RésuméÜber"]),
        "xml http request 2 xmlhttprequest2 httprequest2 request2 résumé über résuméüber"
    );
    assert_eq!(
        workspace_symbol_match_query("ConfigService"),
        "configservice*"
    );
    assert_eq!(
        workspace_symbol_match_query("config service"),
        "config* AND service*"
    );
    assert_eq!(workspace_symbol_match_query("::"), "");
    assert_eq!(
        encode_workspace_symbol_aliases(
            "Symbol",
            "Container",
            &[
                " a ".into(),
                "a".into(),
                "".into(),
                "Symbol".into(),
                "Container".into(),
                "b".into(),
            ],
        ),
        "a\u{1f}b"
    );
}

#[test]
fn range_helpers() {
    let file = ParsedFile::from_source("/project/a.php", "a\n😀b");
    let range = WorkspaceSymbolRange::from_text(&file, TextRange::new(2.into(), 7.into()));
    assert_eq!(
        range.start,
        WorkspaceSymbolPosition {
            line: 1,
            character: 0
        }
    );
    assert_eq!(
        range.end,
        WorkspaceSymbolPosition {
            line: 1,
            character: 3
        }
    );
    assert_eq!(
        WorkspaceSymbolRange::from_text(&file, TextRange::default()),
        WorkspaceSymbolRange::default()
    );
    assert_eq!(WorkspaceSymbolRange::at_line(0).start.line, 0);
    assert_eq!(WorkspaceSymbolRange::at_line(5).start.line, 4);
}

struct SymbolIndexer;

impl Indexer for SymbolIndexer {
    fn id(&self) -> &str {
        "test.symbols"
    }
    fn index(&self, _file: &ParsedFile) -> Result<()> {
        Ok(())
    }
    fn removed_files(&self, _paths: &[String]) -> Result<()> {
        Ok(())
    }
    fn clear(&self) -> Result<()> {
        Ok(())
    }
    fn as_transactional_remover(&self) -> Option<&dyn crate::TransactionalRemover> {
        Some(self)
    }
    fn as_transactional_clearer(&self) -> Option<&dyn crate::TransactionalClearer> {
        Some(self)
    }
    fn as_workspace_symbol_contributor(&self) -> Option<&dyn crate::WorkspaceSymbolContributor> {
        Some(self)
    }
}

impl crate::TransactionalRemover for SymbolIndexer {
    fn removed_files_in(&self, _paths: &[String], _mutation: &Mutation) -> Result<()> {
        Ok(())
    }
}

impl crate::TransactionalClearer for SymbolIndexer {
    fn clear_in(&self, _mutation: &Mutation) -> Result<()> {
        Ok(())
    }
}

impl crate::WorkspaceSymbolContributor for SymbolIndexer {
    fn workspace_symbols(
        &self,
        file: &ParsedFile,
        _prepared: Option<&crate::Prepared>,
    ) -> Result<Vec<WorkspaceSymbol>> {
        Ok(vec![symbol(
            file.source(),
            WorkspaceSymbolKind::CLASS,
            WORKSPACE_SYMBOL_PRIORITY_PHP_TYPE,
        )])
    }
}

#[test]
fn file_scanner_maintains_catalog_lifecycle() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let path = root.path().join("Fixture.php");
    let path_text = path.to_str().unwrap().to_owned();
    std::fs::write(&path, "Before").unwrap();
    let store = Store::open(cache.path().join("indexes.db")).unwrap();
    let catalog = Arc::new(WorkspaceSymbolCatalog::new(&store).unwrap());
    let mut scanner = FileScanner::new(
        root.path().to_str().unwrap(),
        cache.path().join("files.db"),
        Some(store.clone()),
    )
    .unwrap();
    scanner.set_workspace_symbol_catalog(catalog.clone());
    scanner.add_indexer(Arc::new(SymbolIndexer));
    let cancel = CancelToken::new();

    scanner.index_all(&cancel).unwrap();
    assert!(catalog.ready().unwrap());
    assert_eq!(catalog.query("Before", 20).unwrap().len(), 1);

    std::fs::write(&path, "After").unwrap();
    scanner.index_files(&cancel, &[&path_text]).unwrap();
    assert!(catalog.query("Before", 20).unwrap().is_empty());
    assert_eq!(catalog.query("After", 20).unwrap().len(), 1);

    scanner.remove_files(&cancel, &[&path_text]).unwrap();
    assert!(catalog.query("After", 20).unwrap().is_empty());

    scanner.clear_hashes().unwrap();
    assert!(!catalog.ready().unwrap());
    scanner.close().unwrap();
    store.close().unwrap();
}

#[test]
fn compacts_containers_aliases_and_preserves_roundtrip_and_fts_integrity() {
    let (_directory, store) = store();
    let catalog = WorkspaceSymbolCatalog::new(&store).unwrap();
    let cancel = CancelToken::new();

    let containers = [
        "",
        r"Shopware\Core\Content\Product",
        r"Shopware\Core\Content\Product\ProductEntity",
        r"Shopware\Core\Content\Order\OrderEntity",
        "Translation · messages · en-US",
        "Translation · messages · de-DE",
        "Symfony service · ProductRepository",
        r"Shopware\\Core\\DoubleBackslash",
        r"\LeadingBackslash",
        r"TrailingBackslash\",
        " · ",
        r"Mixed\Namespace · Suffix\Leaf",
    ];

    let symbols: Vec<WorkspaceSymbol> = containers
        .iter()
        .enumerate()
        .map(|(index, container)| {
            let name = format!("Sym{index:02}");
            let mut aliases = vec![name.clone()];
            if !container.is_empty() {
                aliases.push((*container).to_owned());
                aliases.push(format!("{container}\\{name}"));
            }
            if index == 1 {
                aliases.push("\u{02}".into());
                aliases.push("\u{03}escaped".into());
            }
            WorkspaceSymbol {
                name,
                container_name: (*container).to_owned(),
                aliases,
                domain: if index % 2 == 0 {
                    "php".into()
                } else {
                    "symfony.service".into()
                },
                kind: WorkspaceSymbolKind::CLASS,
                priority: WORKSPACE_SYMBOL_PRIORITY_PHP_TYPE,
                ..WorkspaceSymbol::default()
            }
        })
        .collect();

    catalog
        .replace_files(
            &cancel,
            &[WorkspaceSymbolDocument {
                path: "/project/Compact.php".into(),
                symbols: symbols.clone(),
            }],
        )
        .unwrap();

    let queried = catalog.query("", 100).unwrap();
    assert_eq!(queried.len(), symbols.len());
    for expected in &symbols {
        let actual = queried
            .iter()
            .find(|item| item.name == expected.name)
            .expect("symbol found");
        assert_eq!(actual.container_name, expected.container_name);
        assert_eq!(actual.domain, expected.domain);
        let expected_aliases: Vec<String> = expected
            .aliases
            .iter()
            .map(|alias| alias.trim())
            .filter(|alias| {
                !alias.is_empty()
                    && *alias != expected.name
                    && (expected.container_name.is_empty() || *alias != expected.container_name)
            })
            .map(str::to_owned)
            .collect();
        assert_eq!(
            actual.aliases, expected_aliases,
            "aliases for {}",
            expected.name
        );

        // Verify stored search_text helper matches full symbol search text.
        let encoded = encode_workspace_symbol_aliases(
            &expected.name,
            &expected.container_name,
            &expected.aliases,
        );
        let mut scratch = SymbolText::default();
        let leaf = workspace_symbol_leaf_name(&expected.container_name);
        assert_eq!(
            index_text_into(&mut scratch, &expected.name, leaf, &encoded),
            workspace_symbol_index_text(expected),
            "index_text parity for {}",
            expected.name
        );
    }

    // Verify ContainerLeafIndex matches workspace_symbol_leaf_name on every container.
    store
        .read(|connection| {
            let index = ContainerLeafIndex::load(connection)?;
            let mut stmt = connection
                .prepare("SELECT s.container_id FROM workspace_symbols s ORDER BY s.id")?;
            let ids: Vec<i64> = stmt
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let names = load_container_names(connection, &ids)?;
            let mut scratch = String::new();
            for id in ids {
                let full = names.get(&id).map(String::as_str).unwrap_or("");
                assert_eq!(
                    index.leaf_name(id, &mut scratch),
                    workspace_symbol_leaf_name(full),
                    "leaf parity for {full:?}"
                );
            }
            Ok(())
        })
        .unwrap();
    store
        .write(|mutation| {
            mutation.with_connection(|connection| {
                connection.connection().execute_batch(
                    "INSERT INTO workspace_symbols_fts(workspace_symbols_fts) VALUES('integrity-check')",
                )?;
                Ok(())
            })
        })
        .unwrap();

    // Verify PHP FQN sentinel was stored compactly (not the full FQN string)
    // and resolves back to the full FQN on query.
    let stored_alias: String = store
        .read(|connection| {
            Ok(connection.query_row(
                "SELECT aliases FROM workspace_symbols WHERE name = 'Sym02'",
                [],
                |row| row.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(stored_alias, "\u{02}");
    let fqn_results = catalog.query("ProductEntity Sym02", 20).unwrap();
    assert_eq!(fqn_results[0].name, "Sym02");
    assert_eq!(
        fqn_results[0].aliases,
        [r"Shopware\Core\Content\Product\ProductEntity\Sym02"]
    );

    // Incremental update + delete + FTS5 integrity check.
    catalog
        .replace_files(
            &cancel,
            &[WorkspaceSymbolDocument {
                path: "/project/Compact.php".into(),
                symbols: vec![WorkspaceSymbol {
                    name: "AndOrNotNear".into(),
                    container_name: "Shopware\\Core\\Keywords".into(),
                    aliases: vec!["Shopware\\Core\\Keywords\\AndOrNotNear".into()],
                    domain: "php".into(),
                    kind: WorkspaceSymbolKind::CLASS,
                    priority: WORKSPACE_SYMBOL_PRIORITY_PHP_TYPE,
                    ..WorkspaceSymbol::default()
                }],
            }],
        )
        .unwrap();
    assert!(catalog.query("Sym01", 20).unwrap().is_empty());
    for keyword in ["and", "or", "not", "near", "and or"] {
        let hits = catalog.query(keyword, 20).unwrap();
        assert_eq!(hits.len(), 1, "keyword query {keyword:?}");
        assert_eq!(hits[0].name, "AndOrNotNear");
    }

    catalog
        .delete_files(&cancel, &["/project/Compact.php".into()])
        .unwrap();
    assert!(catalog.query("AndOrNotNear", 20).unwrap().is_empty());
    store
        .write(|mutation| {
            mutation.with_connection(|connection| {
                connection.connection().execute_batch(
                    "INSERT INTO workspace_symbols_fts(workspace_symbols_fts) VALUES('integrity-check')",
                )?;
                Ok(())
            })
        })
        .unwrap();

    catalog.clear(&cancel).unwrap();
    assert!(catalog.query("", 20).unwrap().is_empty());
    store.close().unwrap();
}

#[test]
fn migrates_legacy_fts4_schema_on_open() {
    let (_directory, store) = store();
    store
        .write(|mutation| {
            mutation.with_connection(|connection| {
                connection.connection().execute_batch(
                    "CREATE TABLE workspace_symbols (
                         id INTEGER PRIMARY KEY,
                         owner_id INTEGER NOT NULL,
                         file_path TEXT NOT NULL DEFAULT '',
                         name TEXT NOT NULL,
                         container_name TEXT NOT NULL DEFAULT '',
                         aliases TEXT NOT NULL DEFAULT '',
                         search_text TEXT NOT NULL,
                         domain TEXT NOT NULL DEFAULT '',
                         kind INTEGER NOT NULL,
                         priority INTEGER NOT NULL,
                         start_line INTEGER NOT NULL,
                         start_character INTEGER NOT NULL,
                         end_line INTEGER NOT NULL,
                         end_character INTEGER NOT NULL
                     );
                     CREATE VIRTUAL TABLE workspace_symbols_fts USING fts4(
                         search_text,
                         content='workspace_symbols',
                         tokenize=unicode61
                     );",
                )?;
                Ok(())
            })
        })
        .unwrap();

    let catalog = WorkspaceSymbolCatalog::new(&store).unwrap();
    catalog
        .replace_files(
            &CancelToken::new(),
            &[WorkspaceSymbolDocument {
                path: "/project/Migrated.php".into(),
                symbols: vec![symbol(
                    "MigratedClass",
                    WorkspaceSymbolKind::CLASS,
                    WORKSPACE_SYMBOL_PRIORITY_PHP_TYPE,
                )],
            }],
        )
        .unwrap();
    let results = catalog.query("MigratedClass", 10).unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "MigratedClass");
    store.close().unwrap();
}
