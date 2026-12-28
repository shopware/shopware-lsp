use std::sync::Arc;

use swlsp_lsp::{CompletionProvider, Context};
use swlsp_store::{Indexer, ParsedFile};
use swlsp_theme::ThemeConfigIndexer;

use crate::completion::ThemeCompletionProvider;
use swlsp_ide::completion::test_support::request_with_cursor;

#[test]
fn theme_variables_are_only_offered_where_a_value_can_stand() {
    let cache = tempfile::tempdir().unwrap();
    let index = Arc::new(ThemeConfigIndexer::new(cache.path(), None).unwrap());
    let theme = r#"{"config": {"fields": {"brand": {"type": "color", "value": "red"}}}}"#;
    index
        .index(&ParsedFile::new(
            "/project/src/Resources/theme.json",
            theme.as_bytes().to_vec(),
        ))
        .unwrap();
    let provider = ThemeCompletionProvider::new(index);
    for (source, expected) in [
        ("@import 'a/|';", 0),
        ("@use \"|\";", 0),
        (".a { @extend .b|; }", 0),
        (".a { @extend %|; }", 0),
        (".a { @include |; }", 0),
        (".a { @include b(|); }", 1),
        (".a { @include b($|); }", 1),
        (".a { color: $|; }", 1),
        (".a { color: |; }", 1),
    ] {
        let request = request_with_cursor("file:///project/src/a.scss", source);
        let items = provider.get_completions(&Context::background(), &request);
        assert_eq!(items.len(), expected, "{source}");
    }
}
