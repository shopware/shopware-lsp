use super::*;
use crate::dal_criteria::Catalog;
use crate::script_criteria::ScriptCriteria;

const TWIG: &str = "file:///project/custom/apps/Demo/Resources/scripts/sample/main.twig";
const JS: &str = "file:///project/Resources/app/administration/src/example.js";
const PHP: &str = "file:///project/src/Query.php";

fn with_filters(test: impl FnOnce(&DalCompletionProvider)) {
    let cache = tempdir();
    let dal = dal_index(&cache);
    let php = swlsp_php::PhpIndex::open(cache.path().join("php"), None).unwrap();
    let source = r"<?php
enum State: string {case Draft='draft';case Published='published';}
class ManufacturerDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'manufacturer';
    const STANDARD = 20;
    protected function defineFields() { return new FieldCollection([
        new EnumField('state','state',State::Draft),
        (new IntField('level','level'))->addFlags(new Choice([10,self::STANDARD],true)),
        (new StringField('type','type'))->addFlags(new Choice(['custom','regular'])),
        (new StringField('partial','partial'))->addFlags(new Choice(['known',self::MISSING],true)),
    ]); }
}";
    index_file(
        dal.as_ref(),
        "/project/src/ManufacturerDefinition.php",
        source,
    );
    index_file(&php, "/project/src/ManufacturerDefinition.php", source);
    let hooks = Arc::new(swlsp_appscript::Index::new(cache.path(), None).unwrap());
    index_file(
        hooks.as_ref(),
        "/project/src/Hook.php",
        r"<?php
namespace Shopware\Core\Framework\DataAbstractionLayer\Facade;
class SampleHook {
    const HOOK_NAME='sample';
    public static function getServiceIds(){return [RepositoryFacadeHookFactory::class];}
}
class RepositoryFacadeHookFactory extends HookServiceFactory {
    public function getName(): string {return 'repository';}
    public function factory(){return new RepositoryFacade();}
}",
    );
    let twig = Arc::new(swlsp_twig::TwigIndexer::new(cache.path(), None).unwrap());
    twig.set_app_scripts(hooks.clone());
    let mut provider = DalCompletionProvider::new(dal.clone());
    provider.criteria.catalog = Arc::new(Catalog::with_php(dal.clone(), None, Some(php.clone())));
    provider.criteria.scripts = Some(Arc::new(ScriptCriteria::new(
        provider.criteria.catalog.clone(),
        twig.clone(),
        Some(php.clone()),
    )));
    test(&provider);
    dal.close().unwrap();
    twig.close().unwrap();
    hooks.close().unwrap();
    php.close().unwrap();
}

fn complete(
    provider: &DalCompletionProvider,
    uri: &str,
    source: &str,
) -> Vec<protocol::CompletionItem> {
    let offset = source.find("<caret>").unwrap();
    let doc = document(uri, &source.replace("<caret>", ""));
    let mut request = positioned(&doc, offset);
    request.syntax = SyntaxContext::new(
        doc,
        request.params.position.line,
        request.params.position.character,
    );
    provider.get_completions(&ctx(), &request)
}

/// The marked fragment must be the only part changed by accepting a choice.
fn edit(
    provider: &DalCompletionProvider,
    uri: &str,
    source: &str,
    fragment: &str,
    label: &str,
    expected: &str,
) {
    let marked = source.replace("<value>", fragment);
    let items = complete(provider, uri, &marked);
    let values = labels(&items);
    let entry = items
        .iter()
        .find(|i| i.label == label)
        .unwrap_or_else(|| panic!("{marked} {values:?}"));
    assert_eq!(values.iter().filter(|v| *v == label).count(), 1);
    let edit = entry.text_edit.as_ref().unwrap();
    let mut actual = marked.replace("<caret>", "");
    let doc = document(uri, &actual);
    let index = doc.line_index();
    let offset = |p: protocol::Position| index.offset_utf16(p.line, p.character) as usize;
    actual.replace_range(
        offset(edit.range.start)..offset(edit.range.end),
        &edit.new_text,
    );
    assert_eq!(actual, source.replace("<value>", expected), "{marked}");
}

#[test]
fn filter_values_php_arguments_and_array_items() {
    with_filters(|provider| {
        for (source, fragment, expected) in [
            (
                "<?php /* 🔎 */ new EqualsFilter('product.manufacturer.state', <value>);",
                "'dr<caret>aft'",
                "'draft'",
            ),
            (
                r"<?php use Shopware\Core\Framework\DataAbstractionLayer\Search\Filter\EqualsFilter as Eq; new Eq(value: <value>, field: 'manufacturer.state');",
                "\"d<caret>ra\"",
                "\"draft\"",
            ),
            (
                "<?php new NotEqualsFilter('manufacturer.state', <value>);",
                "<caret>",
                "'draft'",
            ),
            (
                "<?php new EqualsFilter(field:'manufacturer.state', value: <value>);",
                "<caret>",
                "'draft'",
            ),
            (
                "<?php new EqualsAnyFilter('manufacturer.state', <value>);",
                "<caret>",
                "['draft']",
            ),
            (
                "<?php new NotEqualsAnyFilter('manufacturer.state', ['published', <value>]);",
                "<caret>",
                "'draft'",
            ),
            (
                "<?php new EqualsAnyFilter(value:[<value>, 'published'], field:'manufacturer.state');",
                "'ab<caret>cd'",
                "'draft'",
            ),
            (
                "<?php new EqualsFilter('manufacturer.state', <value>);",
                "dr<caret>",
                "'draft'",
            ),
            (
                "<?php new EqualsFilter('manufacturer.state', <value>",
                "'dr<caret>",
                "'draft'",
            ),
            (
                "<?php new EqualsFilter('manufacturer.state', <value>",
                "<caret>",
                "'draft'",
            ),
        ] {
            edit(provider, PHP, source, fragment, "draft", expected);
        }
        edit(
            provider,
            PHP,
            "<?php new EqualsFilter('manufacturer.level', <value>);",
            "1<caret>5",
            "20",
            "20",
        );
        edit(
            provider,
            PHP,
            "<?php new EqualsFilter('manufacturer.type', <value>);",
            "'<caret>'",
            "custom",
            "'custom'",
        );
        edit(
            provider,
            PHP,
            "<?php new EqualsFilter('manufacturer.partial', <value>);",
            "'<caret>'",
            "known",
            "'known'",
        );
    });
}

fn js(filter: &str) -> String {
    format!(
        "/* 🔎 */ const c=new Criteria(); c.addFilter({filter}); this.repositoryFactory.create('product').search(c);"
    )
}

#[test]
fn filter_values_administration_literals() {
    with_filters(|provider| {
        for (call, fragment, expected) in [
            (
                "Criteria.equals('manufacturer.state', <value>)",
                "\"d<caret>r\"",
                "\"draft\"",
            ),
            (
                "Criteria.equals('manufacturer.state', <value>)",
                "<caret>",
                "'draft'",
            ),
            (
                "Criteria.equalsAny('manufacturer.state', <value>)",
                "<caret>",
                "['draft']",
            ),
            (
                "Criteria.equalsAny('manufacturer.state', [<value>])",
                "<caret>",
                "'draft'",
            ),
            (
                "Criteria.equalsAny('manufacturer.state', ['published', <value>])",
                "'<caret>'",
                "'draft'",
            ),
        ] {
            edit(provider, JS, &js(call), fragment, "draft", expected);
        }
        edit(
            provider,
            "file:///project/View.vue",
            &format!(
                "<script>{}</script>",
                js("Criteria.equals('manufacturer.state', <value>)")
            ),
            "'d<caret>ra'",
            "draft",
            "'draft'",
        );
        edit(
            provider,
            "file:///project/test.ts",
            &js("Criteria.equalsAny('manufacturer.level', [10, <value>])"),
            "'<caret>'",
            "20",
            "'20'",
        );
        edit(
            provider,
            JS,
            &js("Criteria.equals('active', <value>)"),
            "tr<caret>",
            "true",
            "true",
        );
    });
}

fn twig(criteria: &str) -> String {
    format!("🔎 {{% set c = {{{criteria}}} %}}{{% do services.repository.search('product',c) %}}")
}

#[test]
fn filter_values_twig_hashes_lists_and_pipe_segments() {
    with_filters(|provider| {
        for (criteria, fragment, expected) in [
            (
                "filter: {'manufacturer.state': <value>}",
                "'dr<caret>af'",
                "'draft'",
            ),
            (
                "filter: [{type:'equals',field:'manufacturer.state',value:<value>}]",
                "<caret>",
                "'draft'",
            ),
            (
                "filter: [{type:'equals',value:<value>,field:'manufacturer.state'}]",
                "dr<caret>",
                "'draft'",
            ),
            (
                "filter: [{type:'equalsAny',field:'manufacturer.state',value:[<value>]}]",
                "<caret>",
                "'draft'",
            ),
            (
                "filter: [{type:'equalsAll',field:'manufacturer.state',value:['published', <value>]}]",
                "\"d<caret>r\"",
                "\"draft\"",
            ),
            (
                "'post-filter': [{type:'equalsAny',field:'manufacturer.state',value:'published|<value>|other'}]",
                "d<caret>r",
                "draft",
            ),
            (
                "associations:{manufacturer:{filter:[{type:'equals',field:'state',value:<value>}]}}",
                "'<caret>'",
                "'draft'",
            ),
            (
                "filter: [{type:'multi',operator:'or',queries:[{type:'equals',field:'manufacturer.state',value:<value>}]}]",
                "'<caret>'",
                "'draft'",
            ),
        ] {
            edit(provider, TWIG, &twig(criteria), fragment, "draft", expected);
        }
        edit(
            provider,
            TWIG,
            &twig("filter: {'manufacturer.level': <value>}"),
            "'<caret>'",
            "10",
            "'10'",
        );
        edit(
            provider,
            TWIG,
            &twig("filter: {active: <value>}"),
            "<caret>",
            "true",
            "true",
        );
        edit(
            provider,
            TWIG,
            "{% do services.repository.search('product',{filter:[{type:'equals',field:'manufacturer.state',value:<value>",
            "'dr<caret>",
            "draft",
            "'draft'",
        );
        edit(
            provider,
            TWIG,
            "{% do services.repository.search('product',{filter:[{type:'equals',field:'manufacturer.state',value: <value>",
            "<caret>",
            "draft",
            "'draft'",
        );
    });
}

#[test]
fn filter_values_skip_ambiguous_or_computed_inputs() {
    with_filters(|provider| {
        for (uri, source) in [
            (PHP, "<?php new EqualsFilter('state', '<caret>');".into()),
            (
                PHP,
                "<?php new ContainsFilter('manufacturer.state', '<caret>');".into(),
            ),
            (
                PHP,
                "<?php new EqualsFilter('manufacturer.state', '<caret>' . $more);".into(),
            ),
            (
                PHP,
                "<?php new EqualsFilter('manufacturer.state', <caret>$existing);".into(),
            ),
            (
                PHP,
                "<?php new EqualsFilter('manufacturer.state', <caret>'existing');".into(),
            ),
            (
                PHP,
                "<?php new Other\\EqualsFilter('manufacturer.state', '<caret>');".into(),
            ),
            (JS, "Criteria.equals('manufacturer.state','<caret>')".into()),
            (
                JS,
                js("Criteria.equals('manufacturer.state', '<caret>' + other)"),
            ),
            (
                JS,
                js("Criteria.equalsAny('manufacturer.state', [other + '<caret>'])"),
            ),
            (JS, js("Criteria.prefix('manufacturer.state', '<caret>')")),
            (
                TWIG,
                twig(
                    "filter:[{type:'equals',field:'manufacturer.state',value:'draft',value:<caret>}]",
                ),
            ),
            (
                TWIG,
                twig("filter:[{type:'contains',field:'manufacturer.state',value:'<caret>'}]"),
            ),
            (
                TWIG,
                twig("filter:[{type:'equals',field:'manufacturer.state',value:['<caret>']}]"),
            ),
            (
                TWIG,
                twig("filter:[{type:'equalsAny',field:expr,value:['<caret>']}]"),
            ),
            (
                TWIG,
                twig(
                    "filter:[{type:'equalsAny',field:'manufacturer.state',value:['<caret>'|upper]}]",
                ),
            ),
        ] {
            assert!(
                !labels(&complete(provider, uri, &source)).contains(&"draft".to_owned()),
                "{source}"
            );
        }
    });
}
