use std::path::Path;
use std::sync::Arc;

use swlsp_indexer::{Indexer, ParsedFile};

use crate::*;

const PAGE: &str = "Resources/views/storefront/page.html.twig";
const BASE: &str = "Resources/views/storefront/base.html.twig";
const EXTENDS_PAGE: &str = "{% sw_extends '@Storefront/storefront/page.html.twig' %}";
const EXTENDS_BASE: &str = "{% sw_extends '@Storefront/storefront/base.html.twig' %}";

fn absolute(root: &Path, path: &str) -> String {
    root.join(path).to_string_lossy().into_owned()
}

/// The missing overrides of a plugin's `page.html.twig` holding `source`,
/// with `templates` (package directory, view, source) indexed beside it.
fn missing(templates: &[(&str, &str, &str)], source: &str) -> Vec<String> {
    let root = tempfile::tempdir().unwrap();
    let index = Arc::new(TwigIndexer::new(root.path().join("cache"), None).unwrap());
    let current = absolute(root.path(), &format!("custom/plugins/Mine/src/{PAGE}"));
    let mut files: Vec<(String, &str)> = templates
        .iter()
        .map(|(package, view, source)| {
            (absolute(root.path(), &format!("{package}/{view}")), *source)
        })
        .collect();
    files.push((current.clone(), source));
    for (path, source) in files {
        index
            .index(&ParsedFile::new(&path, source.as_bytes().to_vec()))
            .unwrap();
    }
    VersioningService::new(&root.path().to_string_lossy(), Some(index), "")
        .missing_block_overrides(&parse_twig(&current, source))
        .unwrap()
        .into_iter()
        .collect()
}

const CORE: &str = "src/Storefront";
const OTHER: &str = "custom/plugins/Other/src";

fn override_of(name: &str) -> String {
    format!("{EXTENDS_PAGE}{{% block {name} %}}mine{{% endblock %}}")
}

#[test]
fn follows_the_whole_chain() {
    let page = format!("{EXTENDS_BASE}{{% block content %}}{{% endblock %}}");
    let templates = [
        (CORE, PAGE, page.as_str()),
        (CORE, BASE, "{% block head %}{% endblock %}"),
    ];
    assert!(missing(&templates, &override_of("head")).is_empty());
    assert_eq!(missing(&templates, &override_of("removed")), ["removed"]);
    // The page overrides `content`, but its own parent does not have it.
    assert_eq!(missing(&templates, &override_of("content")), ["content"]);
}

#[test]
fn only_top_level_blocks_are_overrides() {
    let templates = [(CORE, PAGE, "{% block content %}{% endblock %}")];
    let source = format!(
        "{EXTENDS_PAGE}{{% block content %}}{{% block added %}}{{% endblock %}}{{% embed 'x.html.twig' %}}{{% block embedded %}}{{% endblock %}}{{% endembed %}}{{% endblock %}}{{% set html %}}{{% block captured %}}{{% endblock %}}{{% endset %}}"
    );
    assert!(missing(&templates, &source).is_empty());
    assert!(missing(&templates, "{% block standalone %}{% endblock %}").is_empty());
}

#[test]
fn another_extension_can_add_the_block_but_not_revive_it() {
    let core = (CORE, PAGE, "{% block content %}{% endblock %}");
    let added = format!(
        "{EXTENDS_PAGE}{{% block content %}}{{% block added %}}{{% endblock %}}{{% endblock %}}"
    );
    assert!(missing(&[core, (OTHER, PAGE, &added)], &override_of("added")).is_empty());
    let same_override = override_of("removed");
    assert_eq!(
        missing(
            &[core, (OTHER, PAGE, &same_override)],
            &override_of("removed")
        ),
        ["removed"]
    );
}

#[test]
fn called_and_imported_blocks_are_rendered() {
    let parent = "{% use '@Storefront/storefront/base.html.twig' %}{% if block('optional') is defined %}{{ sw_block('called') }}{% endif %}";
    let templates = [
        (CORE, PAGE, parent),
        (CORE, BASE, "{% block imported %}{% endblock %}"),
    ];
    for name in ["optional", "called", "imported"] {
        assert!(missing(&templates, &override_of(name)).is_empty(), "{name}");
    }
    assert_eq!(missing(&templates, &override_of("removed")), ["removed"]);

    let own_call = format!(
        "{EXTENDS_PAGE}{{% block helper %}}{{% endblock %}}{{% block imported %}}{{{{ block('helper') }}}}{{% endblock %}}"
    );
    assert!(missing(&templates, &own_call).is_empty());
}

#[test]
fn unknown_parents_report_nothing() {
    let source = override_of("removed");
    // The Storefront is not installed: only another override is known.
    let other = override_of("content");
    assert!(missing(&[], &source).is_empty());
    assert!(missing(&[(OTHER, PAGE, &other)], &source).is_empty());
    // A template further up is not installed.
    let page = format!("{EXTENDS_BASE}{{% block content %}}{{% endblock %}}");
    assert!(missing(&[(CORE, PAGE, &page)], &source).is_empty());
    for dynamic in [
        "{% extends layout %}",
        "{% extends ajax ? 'a.html.twig' : 'b.html.twig' %}",
        "{% if block(name) is defined %}{{ block(name) }}{% endif %}",
    ] {
        assert!(
            missing(&[(CORE, PAGE, dynamic)], &source).is_empty(),
            "{dynamic}"
        );
    }
}
