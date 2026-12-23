use std::sync::Arc;

use swlsp_snippet::SnippetIndexer;
use swlsp_translation::Index;

use super::*;
use crate::diagnostics::twig::TranslationAnalyzer;

pub(super) fn translation_index() -> (Vec<tempfile::TempDir>, Arc<Index>) {
    let cache = tempdir();
    let root = tempdir();
    let index = Arc::new(Index::new(cache.path(), None).unwrap());
    for (filename, source) in [
        ("messages.en.yaml", "hello.world: Hello world\n"),
        ("admin.en.yaml", "admin.dashboard: Dashboard\n"),
        (
            "validators.en.yaml",
            "not.blank: This value should not be blank.\n",
        ),
    ] {
        let path = root.path().join("translations").join(filename);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, source).unwrap();
        index_file(index.as_ref(), &path.to_string_lossy(), source);
    }
    (vec![cache, root], index)
}

#[test]
fn twig_translation_diagnostics() {
    let (_dirs, index) = translation_index();
    let provider = TranslationAnalyzer::new(Some(index), None, None);
    let (_, result) = check_problems(
        &provider,
        "file:///project/template.twig",
        "{{ '{|symfony.translation.key.missing:hello.wrold|}'|trans }}\n{{ 'admin.dashboard'|trans({}, 'admin') }}\n{{ 'missing.key'|trans({}, '{|symfony.translation.domain.missing:admn|}') }}",
    );
    let [key, domain] = result.as_slice() else {
        unreachable!()
    };
    assert!(key.message.contains("hello.wrold"));
    assert!(suggestions(key).contains(&"hello.world".to_owned()));
    assert_eq!(payload_str(key, "domain"), "messages");
    assert_eq!(payload_str(key, "key"), "hello.wrold");
    assert!(domain.message.contains("admn"));
    assert!(suggestions(domain).contains(&"admin".to_owned()));
}

#[test]
fn php_translation_diagnostics_use_receiver_type() {
    let (_dirs, index) = translation_index();
    let php_dir = tempdir();
    let php = php_index(php_dir.path());
    index_file(
        &php,
        "/project/TranslatorInterface.php",
        "<?php
namespace Symfony\\Contracts\\Translation;
interface TranslatorInterface {
    public function trans(string $id, array $parameters = [], ?string $domain = null): string;
}
",
    );
    let provider = TranslationAnalyzer::new(Some(index), Some(php), None);
    let (_, result) = check_problems(
        &provider,
        "file:///project/Controller.php",
        "<?php
namespace App;
use Symfony\\Contracts\\Translation\\TranslatorInterface;
function translate(TranslatorInterface $translator, object $logger): void {
    $translator->trans('hello.world');
    $translator->trans('{|symfony.translation.key.missing:hello.wrold|}');
    $translator->trans('missing.key', domain: '{|symfony.translation.domain.missing:admn|}');
    $logger->trans('ignored');
}",
    );
    for problem in &result {
        assert!(!problem.message.contains("ignored"));
    }
}

#[test]
fn translation_diagnostics_validate_php_doc_assistant_references() {
    let (_dirs, index) = translation_index();
    let php_dir = tempdir();
    let php = php_index(php_dir.path());
    index_file(
        &php,
        "/project/TranslationAssistant.php",
        "<?php
/**
 * @param string $key #TranslationKey
 * @param string $domain #TranslationDomain
 */
function resolve_translation(string $key, string $domain): void {}
/** @param string $key #TranslationKey */
function resolve_default_translation(string $key): void {}
",
    );
    let provider = TranslationAnalyzer::new(Some(index), Some(php), None);
    let (_, result) = check_problems(
        &provider,
        "file:///project/Usage.php",
        "<?php
resolve_translation(key: '{|symfony.translation.key.missing:admin.dashbord|}', domain: 'admin');
resolve_translation(domain: '{|symfony.translation.domain.missing:admn|}', key: 'admin.dashboard');
resolve_default_translation('{|symfony.translation.key.missing:hello.wrold|}');
resolve_default_translation('hello.world');
",
    );
    let [admin_key, domain, default_key] = result.as_slice() else {
        unreachable!()
    };
    assert_eq!(payload_str(admin_key, "domain"), "admin");
    assert!(suggestions(admin_key).contains(&"admin.dashboard".to_owned()));
    assert!(suggestions(domain).contains(&"admin".to_owned()));
    assert_eq!(payload_str(default_key, "domain"), "messages");
    assert!(suggestions(default_key).contains(&"hello.world".to_owned()));
}

const STOREFRONT: &str = "file:///project/src/Resources/views/storefront/page.html.twig";

#[test]
fn storefront_messages_use_both_catalogues_and_respect_twig_domains() {
    let (_dirs, index) = translation_index();
    let snippet_dir = tempdir();
    let snippets = Arc::new(SnippetIndexer::new(snippet_dir.path(), None).unwrap());
    index_file(
        snippets.as_ref(),
        "/project/src/Resources/snippet/storefront.en-GB.json",
        r#"{"checkout":{"title":"Checkout"}}"#,
    );
    let provider = TranslationAnalyzer::new(Some(index), None, Some(snippets));
    check_problems(
        &provider,
        STOREFRONT,
        r#"{{ 'hello.world'|trans }}
{{ 'checkout.title'|trans }}
{{ '{|frontend.snippet.missing:meta.xmlLang|}'|trans|striptags }}
{{ '{|symfony.translation.key.missing:legacy.missing|}'|transchoice(2) }}
{{ 'admin.dashboard'|trans({}, 'admin') }}
{{ 'missing'|trans({}, '{|symfony.translation.domain.missing:admn|}') }}
{% trans_default_domain 'admin' %}
{{ 'admin.dashboard'|trans }}
{{ '{|symfony.translation.key.missing:checkout.title|}'|trans }}
{{ 'checkout.title'|trans({}, 'messages') }}"#,
    );
}

#[test]
fn storefront_checks_static_keys_even_without_a_symfony_catalogue() {
    let cache = tempdir();
    let index = Arc::new(Index::new(cache.path(), None).unwrap());
    let snippets = Arc::new(SnippetIndexer::new(cache.path(), None).unwrap());
    let provider = TranslationAnalyzer::new(Some(index), None, Some(snippets));
    check_problems(
        &provider,
        STOREFRONT,
        r#"{{ ('cookie.' ~ feature ~ '.title')|trans }}
{{ "detail.review#{point}PointRatingText"|trans }}
{{ '{|frontend.snippet.missing:static.missing|}'|trans }}
{{ 'other.key'|trans({}, 'other') }}"#,
    );
}

#[test]
fn twig_outside_storefront_follows_the_indexed_snippet_files() {
    let (_dirs, index) = translation_index();
    let snippet_dir = tempdir();
    let snippets = Arc::new(SnippetIndexer::new(snippet_dir.path(), None).unwrap());
    let provider = TranslationAnalyzer::new(Some(index), None, Some(snippets.clone()));
    let uri = "file:///project/templates/page.twig";
    let symfony = "{{ '{|symfony.translation.key.missing:hello.wrold|}'|trans }}";
    check_problems(&provider, uri, symfony);
    let path = "/project/src/Resources/snippet/storefront.en-GB.json";
    index_file(snippets.as_ref(), path, r#"{"hello":"Hi"}"#);
    check_problems(
        &provider,
        uri,
        "{{ '{|frontend.snippet.missing:hello.wrold|}'|trans }}",
    );
    snippets.removed_files(&[path.to_owned()]).unwrap();
    check_problems(&provider, uri, symfony);
}

#[test]
fn suggestions_are_empty_when_nothing_is_similar() {
    let (_dirs, index) = translation_index();
    let provider = TranslationAnalyzer::new(Some(index), None, None);
    let (_, result) = check_problems(
        &provider,
        "file:///project/template.twig",
        "{{ '{|symfony.translation.key.missing:zzz|}'|trans }}",
    );
    let payload = result[0].payload.as_ref().unwrap();
    assert_eq!(payload["suggestions"], serde_json::json!([]));
}

#[test]
fn validator_messages_written_as_sentences_are_their_own_fallback() {
    let (_dirs, index) = translation_index();
    let provider = TranslationAnalyzer::new(Some(index), None, None);
    check_problems(
        &provider,
        "file:///project/template.twig",
        "{{ 'The currency with code %code% cannot be found'|trans({}, 'validators') }}\n\
         {{ '{|symfony.translation.key.missing:not.blnk|}'|trans({}, 'validators') }}\n\
         {{ '{|symfony.translation.key.missing:A sentence|}'|trans }}",
    );
}

#[test]
fn validator_messages_may_be_storefront_error_snippets() {
    let (_dirs, index) = translation_index();
    let snippet_dir = tempdir();
    let snippets = Arc::new(SnippetIndexer::new(snippet_dir.path(), None).unwrap());
    index_file(
        snippets.as_ref(),
        "/project/src/Resources/snippet/storefront.en-GB.json",
        r#"{"error": {"VIOLATION::ACCEPT_TERMS": "Accept the terms."}, "plain": "Plain"}"#,
    );
    let provider = TranslationAnalyzer::new(Some(index), None, Some(snippets));
    let (_, problems) = check_problems(
        &provider,
        "file:///project/template.twig",
        "{{ 'VIOLATION::ACCEPT_TERMS'|trans({}, 'validators') }}\n\
         {{ 'plain'|trans({}, 'validators') }}\n\
         {{ '{|symfony.translation.key.missing:VIOLATION::ACCEPT_TERM|}'|trans({}, 'validators') }}",
    );
    assert!(
        suggestions(&problems[0]).contains(&"VIOLATION::ACCEPT_TERMS".to_owned()),
        "{:?}",
        suggestions(&problems[0])
    );
}

#[test]
fn storefront_snippet_typos_suggest_frontend_keys_and_fixtures_are_skipped() {
    let (_dirs, index) = translation_index();
    let snippet_dir = tempdir();
    let snippets = Arc::new(SnippetIndexer::new(snippet_dir.path(), None).unwrap());
    index_file(
        snippets.as_ref(),
        "/project/src/Resources/snippet/storefront.en-GB.json",
        r#"{"checkout":{"cartHeader":"Cart"}}"#,
    );
    let provider = TranslationAnalyzer::new(Some(index), None, Some(snippets));
    let (_, problems) = check_problems(
        &provider,
        STOREFRONT,
        "{{ '{|frontend.snippet.missing:checkout.cartHeadr|}'|trans }}\n\
         {{ '{|frontend.snippet.missing:price.$currency|}'|trans }}",
    );
    assert!(
        suggestions(&problems[0]).contains(&"checkout.cartHeader".to_owned()),
        "{:?}",
        suggestions(&problems[0])
    );

    // Fixtures and Administration Vue templates must not fall through to Symfony warnings.
    for skipped_uri in [
        "file:///project/src/Resources/views/storefront/__fixtures__/page.html.twig",
        "file:///project/src/Resources/views/storefront/__mocks__/page.html.twig",
        "file:///project/src/Resources/app/administration/src/component/page.html.twig",
    ] {
        check_problems(&provider, skipped_uri, "{{ 'missing.key'|trans }}");
    }
}
