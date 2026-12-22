use super::*;

fn rename(provider: &Provider, doc: &Arc<TextDocument>, offset: u32) -> protocol::WorkspaceEdit {
    provider
        .rename(
            &ctx(),
            &RenameRequest {
                params: protocol::RenameParams {
                    text_document: identifier(doc),
                    position: position(doc, offset),
                    new_name: "renamed".into(),
                },
                syntax: syntax(doc, offset),
            },
        )
        .unwrap()
        .unwrap()
}

#[test]
fn phpunit_mock_methods() {
    let source = r"<?php
namespace App;
use PHPUnit\Framework\MockObject\MockObject;
interface Base { function search(): void; }
interface Repo extends Base { function save(): void; }
class Other { function method($name) {} function search() {} }
class Example extends \PHPUnit\Framework\TestCase {
    function testIt(Repo&MockObject $typed, Other $ordinary) {
        $typed->method('search');
        $typed->expects($this->once())->method('search');
        $mock = $this->createMock(Repo::class);
        $mock->method('search');
        $this->createStub(Repo::class)->method('search');
        $ordinary->method('search');
        $typed->method('search' . 'Other');
        $typed->method('se');
        $typed->method('');
    }
    function ambiguous(Repo&Other&MockObject $both, Repo|MockObject $maybe) {
        $both->method('search');
        $maybe->method('search');
        $this->createMock(Other::class)->method('search');
    }
}";
    let (_cache, index) = open_index();
    let provider = Provider::new(Some(index.clone()));
    let doc = document(Path::new("/project/Live.php"), source, 1);
    for needle in ["'se'", "''"] {
        let items = completions(&provider, &doc, byte_offset(source, needle) + 1);
        assert_eq!(labels(&items), ["save", "search"]);
        let edit = text_edit(&items[1]);
        assert_eq!(edit.new_text, "search");
        assert_eq!(edit_source(&doc, &edit), needle.trim_matches('\''));
    }
    let offset = byte_offset(source, "'search'") + 1;
    let locations = definitions(&provider, &doc, offset);
    assert_eq!(locations.len(), 1);
    assert_eq!(locations[0].range.start.line, 3);
    let edit = rename(&provider, &doc, offset);
    let changes = &edit.changes[&doc.uri];
    assert_eq!(
        changes
            .iter()
            .map(|e| e.range.start.line)
            .collect::<Vec<_>>(),
        [3, 8, 9, 11, 12]
    );
    for e in changes {
        assert_eq!(edit_source(&doc, e), "search");
        assert_eq!(e.new_text, "renamed");
    }
    index.close().unwrap();
}

#[test]
fn phpunit_data_providers() {
    let source = r"<?php
namespace PHPUnit\Framework {
    abstract class Assert { public static function assertEquals($a, $b): void {} }
    abstract class TestCase extends Assert { public static function any(): object {} }
}
namespace App {
    use PHPUnit\Framework\Attributes\DataProvider as Cases;
    use PHPUnit\Framework\Attributes\DataProviderExternal;
    class Other { public static function rows(): array { return []; } }
    class Example extends \PHPUnit\Framework\TestCase {
        public static function rows(): array { return []; }
        #[Cases('rows')]
        function testRows() {}
        /** @dataProvider rows*/
        function testOld() {}
        #[DataProviderExternal(Other::class, 'rows')]
        function testExternal() {}
        #[Cases('ro')]
        function testComplete() {}
        #[Cases('')]
        function testEmptyComplete() {}
        #[\Another\DataProvider('rows')]
        function testUnrelated() {}
    }
}";
    let (_cache, index) = open_index();
    let provider = Provider::new(Some(index.clone()));
    let doc = document(Path::new("/project/Live.php"), source, 1);
    for needle in ["'ro'", "''"] {
        let items = completions(&provider, &doc, byte_offset(source, needle) + 1);
        // Inherited PHPUnit\Framework\Assert / TestCase statics are excluded.
        assert_eq!(labels(&items), ["rows"]);
    }
    let edit = rename(&provider, &doc, byte_offset(source, "'rows'") + 1);
    let changes = &edit.changes[&doc.uri];
    assert_eq!(
        changes
            .iter()
            .map(|e| e.range.start.line)
            .collect::<Vec<_>>(),
        [10, 11, 13]
    );
    let offset = byte_offset(source, "'rows')]\n        function testExternal") + 1;
    let locations = definitions(&provider, &doc, offset);
    assert_eq!(locations.len(), 1);
    assert_eq!(locations[0].range.start.line, 8);

    // Empty-name completion references must not be persisted into workspace graphs.
    let state = swlsp_lsp_phpanalysis::for_document(&index, &doc)
        .unwrap()
        .unwrap();
    assert!(state.document.references.iter().any(|r| r.name.is_empty()));
    assert!(
        state
            .document
            .workspace_graph()
            .references
            .iter()
            .all(|r| !r.name.is_empty())
    );
    index.close().unwrap();
}
