use super::*;
use crate::completion::twig::TwigCompletionProvider;

const ADMIN: &str =
    "file:///project/src/Resources/app/administration/src/sw-card/sw-card.html.twig";
const PRODUCT_EXPORT: &str =
    "file:///project/src/Resources/app/administration/src/product-export-templates/body.xml.twig";
const STOREFRONT: &str = "file:///project/src/Resources/views/storefront/page.html.twig";

#[test]
fn administration_templates_offer_no_php_twig_names() {
    let dir = tmp();
    let twig = twig_index(&dir);
    index(
        twig.as_ref(),
        "/project/src/AppExtension.php",
        r#"<?php
class AppExtension extends \Twig\Extension\AbstractExtension
{
    public function getFunctions(): array { return [new \Twig\TwigFunction('app_url', $this->url(...))]; }
    public function getFilters(): array { return [new \Twig\TwigFilter('app_price', $this->price(...))]; }
    public function getTests(): array { return [new \Twig\TwigTest('app_valid', $this->valid(...))]; }
    public function url(string $path): string { return ''; }
    public function price(int $value): string { return ''; }
    public function valid(int $value): bool { return true; }
}"#,
    );
    let provider = TwigCompletionProvider::new("/project", Some(twig), None, None);
    let offered = |uri: &str, source: &str| labels(&caret_items(&provider, uri, source));

    for source in ["{{ <caret> }}", "{{ a | <caret> }}", "{{ a is <caret> }}"] {
        assert!(!offered(STOREFRONT, source).is_empty(), "{source}");
        assert!(!offered(PRODUCT_EXPORT, source).is_empty(), "{source}");
        assert!(offered(ADMIN, source).is_empty(), "{source}");
        assert!(
            offered(&ADMIN.replace(".html.twig", ".twig"), source).is_empty(),
            "{source}"
        );
    }
    assert!(offered(ADMIN, "{% set a = <caret> %}").is_empty());
    assert!(offered(ADMIN, "{% extends '<caret>' %}").is_empty());

    assert_eq!(
        offered(ADMIN, "{% if a is <caret> %}"),
        [
            "defined",
            "divisible by",
            "empty",
            "even",
            "iterable",
            "none",
            "odd",
            "same as"
        ]
    );
    assert!(offered(ADMIN, "{% if a <caret> %}").contains(&"and".to_owned()));
}
