use super::*;
use crate::diagnostics::ComponentPropAnalyzer;
use swlsp_twigcomponent::Index;

const URI: &str = "file:///project/templates/page.html.twig";
const CARD: &str = "/project/templates/components/Card.html.twig";

fn fixture(cache: &Path, source: &str) -> ComponentPropAnalyzer {
    let twig = twig_index(cache);
    let php = Some(php_index(cache));
    let components = Arc::new(Index::new(cache, None).unwrap());
    crate::set_component_test_deps(&components, php.clone(), Some(twig.clone()));
    index_file(twig.as_ref(), CARD, source);
    index_file(components.as_ref(), CARD, source);
    ComponentPropAnalyzer {
        components,
        twig,
        php,
    }
}

#[test]
fn component_props_check_static_calls_and_skip_ambiguous_inputs() {
    let cache = tempdir();
    let analyzer = fixture(
        cache.path(),
        r#"
{# @prop label string
   @prop count int|null
   @prop active bool
   @prop variant 'info'|'danger'
#}
{% props label, count = null, active = false, variant = 'info', classe = null, border = null, corner = null %}
"#,
    );
    let (_, problems) = check_problems(
        &analyzer,
        URI,
        r#"
<twig:{|twig.component.prop.missing:Card|} class="a" data-id="b" aria-label="b" attributes="x" />
<twig:Card {|twig.component.prop.typo:lable|}="x" count={|twig.component.prop.type:"42"|} />
<twig:Card label="x" active :count="null" variant="info" />
<twig:Card label="x" :count={|twig.component.prop.type:"false"|} variant={|twig.component.prop.type:"blue"|} />
<twig:Card :label="unknown" count="{{ unknown }}" />
<twig:Card label="{{ 'fine' }}" count={|twig.component.prop.type:"{{ false }}"|} />
<twig:Card label="x" count="{{ 2 }}" />
{{ component('{|twig.component.prop.missing:Card|}') }}
{{ component(name: 'Card', props: {'{|twig.component.prop.typo:labal|}': 'x', active: {|twig.component.prop.type:'false'|} }) }}
{% component 'Card' with {label: {|twig.component.prop.type:42|}, count: null} %}{% endcomponent %}
{% component '{|twig.component.prop.missing:Card|}' %}{% endcomponent %}
{% set count = 'x' %}
<twig:Card label="x" :count={|twig.component.prop.type:"count"|} />
{{ component('Card', { label: 'ok', {|twig.component.prop.type:count|} }) }}
{{ component('Card', {label: dynamic, lable: true, extra: {count: false}, corder: 0}) }}
{{ component(name, {}) }}
{{ component('Card', data) }}
{{ component('Card', { (key): val }) }}
{{ component('Card', { label: 1, label: 'a' }) }}
{{ component('Card', {label: 1}|merge(data)) }}
<twig:Card {{ attrs }} />
<twig:Unknown />
<twig:Card label="x" :active="a ? b : c" />
{% set label = 'outer' %}
{% component 'Card' %}{% endcomponent %}
<twig:Card>Using outer scope</twig:Card>
"#,
    );
    assert!(
        problems
            .iter()
            .filter(|p| p.id.as_str() == "twig.component.prop.missing")
            .all(|p| p.fixes.is_empty())
    );
}

#[test]
fn component_props_use_php_mount_signature_and_writable_fields() {
    let cache = tempdir();
    let analyzer = fixture(cache.path(), "");
    let path = "/project/src/Twig/Components/Badge.php";
    let source = r"<?php namespace App\Twig\Components;
use Symfony\UX\TwigComponent\Attribute\AsTwigComponent;
use Symfony\UX\TwigComponent\Attribute\ExposeInTemplate;
class Base { public int $count = 0; }
#[AsTwigComponent]
final class Badge extends Base {
    public int $label;
    public static int $constant;
    public readonly int $secret;
    #[ExposeInTemplate] public function getTotal(): int { return 1; }
    public function mount(string $label, bool $active = true): void {}
}
#[AsTwigComponent]
class Hook {
    #[\Symfony\UX\TwigComponent\Attribute\PreMount] public function setup(array $data): array {return $data;}
    public function mount(string $label): void {}
}";
    index_file(analyzer.php.as_ref().unwrap(), path, source);
    index_file(analyzer.components.as_ref(), path, source);
    check_problems(
        &analyzer,
        URI,
        r#"
<twig:{|twig.component.prop.missing:Badge|} />
<twig:Badge label="hello" constant="abc" secret="abc" total="abc" />
<twig:Badge :label={|twig.component.prop.type:"42"|} count={|twig.component.prop.type:"x"|} />
{{ component('Badge', { {|twig.component.prop.typo:lable|}: value, active: {|twig.component.prop.type:42|} }) }}
<twig:Hook />
"#,
    );
}

#[test]
fn component_props_skip_incomplete_or_dynamic_calls() {
    let cache = tempdir();
    let analyzer = fixture(cache.path(), "{% props label %}");
    for source in [
        "<twig:Card ",
        "<twig:Card :lable />",
        "<twig:Card label=",
        "<twig:Card {% if condition %}label=\"x\"{% endif %} />",
        "{{ component('Card', { ...data }) }}",
        "{{ component('Card', {label: }) }}",
        "{{ component('Card', {",
        "{{ component('Card' ~ suffix) }}",
        "{% component 'Card' with variables %}{% endcomponent %}",
    ] {
        check_problems(&analyzer, URI, source);
    }
}
