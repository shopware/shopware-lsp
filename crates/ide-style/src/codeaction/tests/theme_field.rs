use std::collections::BTreeMap;

use swlsp_ide::codeaction::testing::{
    GenerationTestHost, apply_code_action_edit, request_at, snapshot,
};
use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_uriutil::file_uri;

use super::*;

const SCSS: &str = "custom/plugins/Plant/src/Resources/app/storefront/src/scss/base.scss";
const OVERRIDES: &str = "custom/plugins/Plant/src/Resources/app/storefront/src/scss/overrides.scss";
const THEME: &str = "custom/plugins/Plant/src/Resources/theme.json";
const STOREFRONT: &str = "vendor/shopware/storefront/Resources/app/storefront/src/scss";
const EMPTY: &str = "{\n  \"config\": {\n    \"fields\": {}\n  }\n}\n";

/// The files the action at `|` in the first one changes, `None` when it is
/// not offered.
fn act(files: &[(&str, &str)]) -> Option<BTreeMap<String, String>> {
    let root = tempfile::tempdir().unwrap();
    let index = Arc::new(Index::new(root.path().join("cache"), None).unwrap());
    let mut documents = GenerationTestHost::default();
    let mut sources = BTreeMap::new();
    for (name, source) in files {
        let path = root.path().join(name).to_string_lossy().into_owned();
        let source = source.replacen('|', "", 1);
        let uri = file_uri(&path);
        documents
            .snapshots
            .insert(uri.clone(), snapshot(&uri, &source, 2));
        index
            .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
            .unwrap();
        sources.insert(uri, ((*name).to_owned(), source));
    }
    let (name, marked) = files[0];
    let offset = marked.find('|').unwrap() as u32;
    let uri = file_uri(&root.path().join(name).to_string_lossy());
    let request = request_at(&uri, &marked.replacen('|', "", 1), offset, offset);
    let actions = ThemeFieldActionProvider::new(Some(index), Arc::new(documents))
        .get_code_actions(&Context::background(), &request);
    let action = actions.first()?;
    assert_eq!(action.title, "Shopware: Move $leaf to theme.json");
    let changes = &action.edit.as_ref().unwrap().changes;
    Some(
        changes
            .keys()
            .map(|uri| {
                let (name, source) = &sources[uri];
                (name.clone(), apply_code_action_edit(source, action, uri))
            })
            .collect(),
    )
}

/// The type and value of the field for `$leaf: value;`.
fn moved(value: &str) -> Option<(String, serde_json::Value)> {
    let source = format!("$le|af: {value};\n");
    let changes = act(&[(SCSS, &source), (THEME, EMPTY)])?;
    assert_eq!(changes[SCSS], "");
    let theme: serde_json::Value = serde_json::from_str(&changes[THEME]).unwrap();
    let field = &theme["config"]["fields"]["leaf"];
    Some((
        field["type"].as_str().unwrap().to_owned(),
        field["value"].clone(),
    ))
}

#[test]
fn a_variable_moves_with_its_value() {
    let changes = act(&[
        (
            SCSS,
            "// Colors\n$stem: 1px;\n$leaf: #0|70 !default;\n\n.a { color: $leaf; }\n",
        ),
        (THEME, EMPTY),
    ])
    .unwrap();
    assert_eq!(
        changes[SCSS],
        "// Colors\n$stem: 1px;\n\n.a { color: $leaf; }\n"
    );
    assert_eq!(
        changes[THEME],
        "{\n  \"config\": {\n    \"fields\": {\n      \"leaf\": {\n        \"type\": \"color\",\n        \"value\": \"#070\",\n        \"editable\": true\n      }\n    }\n  }\n}\n"
    );

    // What shares the line stays.
    for (source, rest) in [
        (
            "$stem: 1px; $|leaf: 2px; // wide\n",
            "$stem: 1px;  // wide\n",
        ),
        ("/* a */ $|leaf: 2px;", "/* a */ "),
        ("  $|leaf: 2px;", ""),
    ] {
        assert_eq!(act(&[(SCSS, source), (THEME, EMPTY)]).unwrap()[SCSS], rest);
    }
}

#[test]
fn the_type_follows_from_the_value() {
    for (value, kind) in [
        ("#0a0b0c", "color"),
        ("rebeccapurple", "color"),
        ("rgb(1, 20, 255)", "color"),
        ("rgba(0, 0, 0, .5)", "color"),
        ("hsl(120, 50%, 50%)", "color"),
        // Shopware's validator does not take these for colors.
        ("transparent", "text"),
        ("rgba(0, 0, 0)", "text"),
        ("rgb(300, 0, 0)", "text"),
        ("var(--leaf)", "text"),
        ("5px", "text"),
        ("1.6", "text"),
        ("0 0 4px rgba(0, 0, 0, 0.2)", "text"),
        ("calc(100% - 4px)", "text"),
        ("\"Inter\", sans-serif", "fontFamily"),
    ] {
        assert_eq!(moved(value), Some((kind.to_owned(), value.into())));
    }
    assert_eq!(moved("576"), Some(("number".to_owned(), 576.into())));
}

#[test]
fn a_value_that_needs_the_stylesheet_stays() {
    for value in [
        "$stem",
        "darken($stem, 5%)",
        "\"#{$stem}\"",
        "rem(16px)",
        "(a: 1px, b: 2px)",
        "true",
        "null",
        "1px /* a */",
        "1px\n  2px",
        "",
    ] {
        assert_eq!(moved(value), None, "{value}");
    }
}

#[test]
fn only_a_declaration_that_counts_everywhere_moves() {
    // A usage, a local variable and a part of a condition.
    for source in [
        "$leaf: 1px; .a { width: $l|eaf; }",
        ".a { $l|eaf: 1px; }",
        "@if $a { $l|eaf: 1px !global; }",
        "$l|eaf: 1px",
        "$l|eaf: 1px; $leaf: 2px;",
    ] {
        assert_eq!(act(&[(SCSS, source), (THEME, EMPTY)]), None, "{source}");
    }
    let leaf = (SCSS, "$l|eaf: 1px;");
    let variables = format!("{STOREFRONT}/_variables.scss");
    let other_theme = "custom/plugins/Other/src/Resources/app/storefront/src/scss/base.scss";
    let other_config = "custom/plugins/Other/src/Resources/theme.json";
    let field = "{\"config\": {\"fields\": {\"leaf\": {\"type\": \"text\"}}}}";
    let offered = |files: &[(&str, &str)]| act(files).is_some();
    assert!(offered(&[
        leaf,
        (THEME, EMPTY),
        (other_theme, "$leaf: 2px;")
    ]));
    assert!(!offered(&[
        leaf,
        (THEME, EMPTY),
        (OVERRIDES, "$leaf: 2px;")
    ]));
    assert!(!offered(&[leaf, (THEME, field)]));
    assert!(offered(&[leaf, (THEME, EMPTY), (other_config, field)]));
    assert!(!offered(&[leaf]));

    // The Storefront's own styles read the value once it comes first, as it
    // does in overrides.scss.
    let default = (variables.as_str(), "$leaf: 2px !default;");
    assert!(!offered(&[leaf, (THEME, EMPTY), default]));
    assert!(offered(&[
        (OVERRIDES, "$l|eaf: 1px;"),
        (THEME, EMPTY),
        default
    ]));

    let storefront_config = "vendor/shopware/storefront/Resources/theme.json";
    let default = (storefront_config, field);
    assert!(!offered(&[leaf, (THEME, EMPTY), default]));
    assert!(offered(&[
        (OVERRIDES, "$l|eaf: 1px;"),
        (THEME, EMPTY),
        default
    ]));

    let administration = "custom/plugins/Plant/src/Resources/app/administration/src/a.scss";
    assert!(!offered(&[
        (administration, "$l|eaf: 1px;"),
        (THEME, EMPTY)
    ]));
}
