use super::indexer::{index_php, php_index};
use crate::macros::direct_child;
use crate::{ContainerGlobal, PhpAccessResolver, ServiceProvider, ServiceTarget, TwigIndexer};
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};
use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_parser_twig::{
    query,
    syntax::{TWIG_EXPRESSION, TWIG_VAR},
};
use swlsp_php::PhpIndex;

#[derive(Default)]
struct MockServicesState {
    revision: u64,
    entries: BTreeMap<String, (ServiceTarget, Vec<String>)>,
}

#[derive(Default)]
struct MockServices {
    state: RwLock<MockServicesState>,
}

impl MockServices {
    fn set(&self, entries: &[(&str, &str, &[&str])]) {
        let mut guard = self.state.write().unwrap();
        guard.revision += 1;
        guard.entries.clear();
        for (id, class, tags) in entries {
            guard.entries.insert(
                (*id).to_owned(),
                (
                    ServiceTarget {
                        class: (*class).to_owned(),
                        alias_target: String::new(),
                    },
                    tags.iter().map(|tag| (*tag).to_owned()).collect(),
                ),
            );
        }
    }

    fn clear(&self) {
        self.set(&[]);
    }
}

impl ServiceProvider for MockServices {
    fn revision(&self) -> u64 {
        self.state.read().unwrap().revision
    }

    fn twig_globals(&self) -> Vec<ContainerGlobal> {
        Vec::new()
    }

    fn service_by_id(&self, id: &str) -> swlsp_indexer::Result<Option<ServiceTarget>> {
        Ok(self
            .state
            .read()
            .unwrap()
            .entries
            .get(id)
            .map(|(target, _)| target.clone()))
    }

    fn services_by_tag(&self, tag: &str) -> swlsp_indexer::Result<Vec<String>> {
        Ok(self
            .state
            .read()
            .unwrap()
            .entries
            .iter()
            .filter(|(_, (_, tags))| tags.iter().any(|t| t == tag))
            .map(|(id, _)| id.clone())
            .collect())
    }
}

const TEASER_SERVICE: &[(&str, &str, &[&str])] = &[(
    "plugin.teaser",
    r"App\TeaserResolver",
    &["shopware.cms.data_resolver"],
)];

const SLOT: &str = r"<?php
namespace Shopware\Core\Content\Cms\Aggregate\CmsSlot;
class CmsSlotEntity {
    public function getData(): \App\BaseStruct {}
}";
const RESOLVER: &str = r"<?php
namespace App;
use Shopware\Core\Content\Cms\Aggregate\CmsSlot\CmsSlotEntity as Slot;
use Plugin\TeaserStruct as Teaser;
class TeaserResolver {
    private const TYPE = 'my-teaser';
    public function getType(): string { return self::TYPE; }
    public function enrich(Slot $item): void {
        $other->setData(new Other());
        $local = static function(Slot $item) { $item->setData(new Other()); };
        $data = new Teaser();
        $item->setData($data);
    }
}";
const TEMPLATE: &str = "/project/custom/plugins/Theme/src/Resources/views/storefront/element/cms-element-my-teaser.html.twig";

fn file(path: &str, source: &str) -> ParsedFile {
    ParsedFile::new(path, source.as_bytes().to_vec())
}

fn printed(php: &PhpIndex, twig: &TwigIndexer, path: &str, source: &str) -> Vec<String> {
    let root = swlsp_parser_twig::parse(source).root();
    let resolver = PhpAccessResolver::new(Some(php), Some(twig)).for_document(&root);
    query::iterate_nodes(&root, &[TWIG_VAR])
        .map(|print| {
            resolver
                .expression_type(path, &root, direct_child(&print, TWIG_EXPRESSION).as_ref())
                .to_string()
        })
        .collect()
}

#[test]
fn cms_resolver_types_follow_services_php_and_cache_restarts() {
    let temp = tempfile::tempdir().unwrap();
    let cache = temp.path();
    let php = php_index(cache);
    let services = Arc::new(MockServices::default());
    let open = || {
        let twig = TwigIndexer::new(cache, None).unwrap();
        twig.set_dependencies(Some(php.clone()), Some(services.clone()));
        twig
    };
    let resolver = "/project/src/TeaserResolver.php";
    index_php(&php, "/project/src/Slot.php", SLOT);
    index_php(
        &php,
        "/project/src/Teaser.php",
        r"<?php namespace Plugin; class TeaserStruct { public string $title; }",
    );
    let update = |twig: &TwigIndexer, source: &str| {
        let parsed = file(resolver, source);
        twig.index(&parsed).unwrap();
        php.index(&parsed).unwrap();
    };
    let types = |twig: &TwigIndexer| {
        printed(
            &php,
            twig,
            TEMPLATE,
            "{{ element.data }}{{ element.data.title }}",
        )
    };
    let first = open();
    update(&first, RESOLVER);
    assert_eq!(types(&first), ["unknown", "unknown"]);
    services.set(TEASER_SERVICE);
    assert_eq!(types(&first), [r"Plugin\TeaserStruct", "string"]);
    first.close().unwrap();

    let twig = open();
    assert_eq!(types(&twig), [r"Plugin\TeaserStruct", "string"]);
    assert_eq!(
        printed(
            &php,
            &twig,
            "/project/templates/cms-element-my-teaser.html.twig",
            "{{ element.data }}"
        ),
        ["unknown"]
    );
    let override_path = "/project/templates/override.html.twig";
    let explicit = swlsp_parser_twig::parse(
        "{% sw_include '@Storefront/storefront/element/cms-element-my-teaser.html.twig' with {element: {data: other}} %}",
    );
    twig.set_open_template(override_path, Some(&explicit.tree));
    assert_eq!(types(&twig), ["unknown", "unknown"]);
    let root = swlsp_parser_twig::parse("{{ element.data.title }}").root();
    let accessor = query::iterate_nodes(&root, &[swlsp_parser_twig::syntax::TWIG_ACCESSOR])
        .next()
        .unwrap();
    let suggestions =
        PhpAccessResolver::for_suggestions(Some(&php), Some(&twig)).for_document(&root);
    assert_eq!(
        suggestions
            .accessor_receiver_type(TEMPLATE, &root, &accessor)
            .to_string(),
        r"Plugin\TeaserStruct"
    );
    twig.set_open_template(override_path, None);
    let shadow = r"{# @var other \Shopware\Core\Content\Cms\Aggregate\CmsSlot\CmsSlotEntity #}
        {{ other.data }}{% set element = other %}{{ element.data }}";
    assert_eq!(
        printed(&php, &twig, TEMPLATE, shadow),
        [r"App\BaseStruct", r"App\BaseStruct"]
    );
    services.clear();
    assert_eq!(types(&twig), ["unknown", "unknown"]);
    services.set(TEASER_SERVICE);
    assert_eq!(types(&twig), [r"Plugin\TeaserStruct", "string"]);

    let direct = RESOLVER
        .replace("self::TYPE", "'my-teaser'")
        .replace("$item->setData($data)", "$item->setData(new Other())");
    update(&twig, &direct);
    assert_eq!(types(&twig), [r"App\Other", "unknown"]);
    update(&twig, &direct.replace("my-teaser", "new-name"));
    assert_eq!(types(&twig), ["unknown", "unknown"]);
    update(&twig, &direct.replace("setData", "unrelated"));
    assert_eq!(types(&twig), [r"App\BaseStruct", "unknown"]);
    update(&twig, RESOLVER);
    twig.removed_files(&[resolver.to_owned()]).unwrap();
    assert_eq!(types(&twig), [r"App\BaseStruct", "unknown"]);
    twig.close().unwrap();
    php.close().unwrap();
}

#[test]
fn cms_dispatch_uses_inherited_enrich_and_rejects_competing_resolvers() {
    let temp = tempfile::tempdir().unwrap();
    let cache = temp.path();
    let php = php_index(cache);
    let services = Arc::new(MockServices::default());
    let twig = TwigIndexer::new(cache, None).unwrap();
    twig.set_dependencies(Some(php.clone()), Some(services.clone()));
    index_php(&php, "/project/Slot.php", SLOT);
    let types = || printed(&php, &twig, TEMPLATE, "{{ element.data }}");
    services.set(TEASER_SERVICE);
    let source = r"<?php
        namespace App;
        use Shopware\Core\Content\Cms\Aggregate\CmsSlot\CmsSlotEntity;
        class Names { public const PROMO = 'my-teaser'; }
        abstract class BaseResolver {
            public function enrich(CmsSlotEntity $slot): void {
                $slot->setData(new Promotion());
            }
        }
        class TeaserResolver extends BaseResolver {
            public function getType(): string { return Names::PROMO; }
        }
        class OtherResolver {
            public function getType(): string { return 'my-teaser'; }
            public function enrich(CmsSlotEntity $slot): void {
                $slot->setData(new Other());
            }
        }";
    let update = |src: &str| {
        let parsed = file("/project/Resolvers.php", src);
        twig.index(&parsed).unwrap();
        php.index(&parsed).unwrap();
    };
    update(source);
    assert_eq!(types(), [r"App\Promotion"]);
    services.set(&[
        (
            "plugin.teaser",
            r"App\TeaserResolver",
            &["shopware.cms.data_resolver"],
        ),
        (
            r"App\OtherResolver",
            r"App\OtherResolver",
            &["shopware.cms.data_resolver"],
        ),
    ]);
    assert_eq!(types(), ["unknown"]);
    services.set(TEASER_SERVICE);
    assert_eq!(types(), [r"App\Promotion"]);
    update(&source.replace("Names::PROMO", "$this->unresolved()"));
    assert_eq!(types(), ["unknown"]);
    update(&source.replace(
        "$slot->setData(new Promotion());",
        "if ($other) { $slot->setData(new Other()); } else { $slot->setData(new Promotion()); }",
    ));
    assert_eq!(types(), [r"App\BaseStruct"]);
    twig.close().unwrap();
    php.close().unwrap();
}

#[test]
fn cms_loader_return_types_follow_the_php_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let cache = temp.path();
    let php = php_index(cache);
    let services = Arc::new(MockServices::default());
    let twig = TwigIndexer::new(cache, None).unwrap();
    twig.set_dependencies(Some(php.clone()), Some(services.clone()));
    index_php(&php, "/project/Slot.php", SLOT);
    services.set(TEASER_SERVICE);
    let source = r"<?php namespace App;
        use Shopware\Core\Content\Cms\Aggregate\CmsSlot\CmsSlotEntity;
        class TeaserResolver {
            public function __construct(private readonly Loader $loader) {}
            public function getType(): string { return 'my-teaser'; }
            public function enrich(CmsSlotEntity $slot): void {
                $tree = $this->loader->load($slot);
                $slot->setData($tree);
            }
        }";
    let update = |src: &str| {
        let parsed = file("/project/TeaserResolver.php", src);
        twig.index(&parsed).unwrap();
        php.index(&parsed).unwrap();
    };
    let types = || printed(&php, &twig, TEMPLATE, "{{ element.data }}");
    update(source);
    assert_eq!(types(), [r"App\BaseStruct"]);
    let loader = "/project/Loader.php";
    let interface = "<?php namespace App; interface Loader { public function load($slot): Tree; }";
    index_php(&php, loader, interface);
    assert_eq!(types(), [r"App\Tree"]);
    index_php(&php, loader, &interface.replace("Tree", "UpdatedTree"));
    assert_eq!(types(), [r"App\UpdatedTree"]);
    update(&source.replace("setData($tree)", "setData($this->loader->load($slot))"));
    assert_eq!(types(), [r"App\UpdatedTree"]);
    php.removed_files(&[loader.to_owned()]).unwrap();
    assert_eq!(types(), [r"App\BaseStruct"]);
    twig.close().unwrap();
    php.close().unwrap();
}

struct BlockRegistry;

impl crate::CmsConfigProvider for BlockRegistry {
    fn cms_block(&self, name: &str) -> Option<crate::CmsBlock> {
        (name == "promo").then(|| crate::CmsBlock {
            name: name.to_owned(),
            path: "/project/promo.ts".into(),
            live_source: None,
            slots: [(
                "left".into(),
                crate::CmsBlockSlot {
                    element: "my-teaser".into(),
                    range: Default::default(),
                },
            )]
            .into(),
        })
    }

    fn cms_config(&self, _: &str) -> Option<crate::CmsConfig> {
        None
    }
}

const BLOCK_TEMPLATE: &str =
    "/project/custom/plugins/Theme/src/Resources/views/storefront/block/cms-block-promo.html.twig";

#[test]
fn cms_block_defaults_specialize_data_only_for_unambiguous_suggestions() {
    let temp = tempfile::tempdir().unwrap();
    let cache = temp.path();
    let php = php_index(cache);
    let services = Arc::new(MockServices::default());
    let twig = TwigIndexer::new(cache, None).unwrap();
    twig.set_dependencies(Some(php.clone()), Some(services.clone()));
    twig.set_cms_config_provider(Arc::new(BlockRegistry));
    index_php(&php, "/project/Slot.php", SLOT);
    index_php(
        &php,
        "/project/Teaser.php",
        r"<?php namespace Plugin; class TeaserStruct { public string $title; }",
    );
    let parsed = file("/project/TeaserResolver.php", RESOLVER);
    twig.index(&parsed).unwrap();
    php.index(&parsed).unwrap();
    services.set(TEASER_SERVICE);
    let suggestions = |source: &str| {
        let root = swlsp_parser_twig::parse(source).root();
        let resolver =
            PhpAccessResolver::for_suggestions(Some(&php), Some(&twig)).for_document(&root);
        query::iterate_nodes(&root, &[TWIG_VAR])
            .map(|print| {
                resolver
                    .expression_type(
                        BLOCK_TEMPLATE,
                        &root,
                        direct_child(&print, TWIG_EXPRESSION).as_ref(),
                    )
                    .to_string()
            })
            .collect::<Vec<_>>()
    };
    let source = "{% set element = block.slots.getSlot('left') %}{% set alias = element %}{{ element.data }}{{ alias.data.title }}{{ block.slots.getSlot('left').data.title }}";
    assert_eq!(
        suggestions(source),
        [r"Plugin\TeaserStruct", "string", "string"]
    );
    assert_eq!(
        printed(&php, &twig, BLOCK_TEMPLATE, source),
        ["unknown", "unknown", "unknown"]
    );
    for source in [
        "{% if cond %}{% set element = block.slots.getSlot('left') %}{% endif %}{{ element.data }}",
        "{% set element = block.slots.getSlot('left') %}{% set element = other %}{{ element.data }}",
        "{% set element = block.slots.getSlot('left') %}{% with { element: other } %}{{ element.data }}{% endwith %}",
        "{% set element = block.slots.getSlot('left') %}{% for element in all %}{{ element.data }}{% endfor %}",
        "{{ block.slots.getSlot(variable).data }}",
        "{{ block.slots.getSlot('missing').data }}",
    ] {
        assert_ne!(suggestions(source), [r"Plugin\TeaserStruct"], "{source}");
    }
    twig.close().unwrap();
    php.close().unwrap();
}

#[test]
fn cms_block_slot_arguments_respect_scope_and_literal_boundaries() {
    let temp = tempfile::tempdir().unwrap();
    let twig = TwigIndexer::new(temp.path(), None).unwrap();
    twig.set_cms_config_provider(Arc::new(BlockRegistry));
    let slot = |path: &str, source: &str| {
        let root = swlsp_parser_twig::parse(source).root();
        let node = query::iterate_nodes(&root, &[swlsp_parser_twig::syntax::TWIG_LITERAL_STRING])
            .next()
            .unwrap();
        twig.cms_slot_argument(path, &root, &node)
    };
    let call = "{{ block.slots.getSlot('left') }}";
    assert_eq!(slot(BLOCK_TEMPLATE, call).unwrap().name, "left");
    assert!(slot(BLOCK_TEMPLATE, "{{ block.slots.getSlot(slot: 'left') }}").is_some());
    assert!(slot("/project/templates/cms-block-promo.html.twig", call).is_none());
    for source in [
        "{{ other.slots.getSlot('left') }}",
        "{{ block.slots.getSlot('left' ~ suffix) }}",
        "{{ block.slots.getSlot('left', extra) }}",
        "{{ block.slots.getSlot(other: 'left') }}",
        "{{ block.slots.getSlot(\"left#{suffix}\") }}",
        "{% set block = other %}{{ block.slots.getSlot('left') }}",
        "{% for block in blocks %}{{ block.slots.getSlot('left') }}{% endfor %}",
        "{% with { block: other } %}{{ block.slots.getSlot('left') }}{% endwith %}",
        "{% macro render(block) %}{{ block.slots.getSlot('left') }}{% endmacro %}",
        r"{# @var block \App\Other #}{{ block.slots.getSlot('left') }}",
    ] {
        assert!(slot(BLOCK_TEMPLATE, source).is_none(), "{source}");
    }
    twig.close().unwrap();
}

#[test]
fn guards_specialize_a_cms_slot_by_its_actual_element_type() {
    let temp = tempfile::tempdir().unwrap();
    let cache = temp.path();
    let php = php_index(cache);
    let services = Arc::new(MockServices::default());
    let twig = TwigIndexer::new(cache, None).unwrap();
    twig.set_dependencies(Some(php.clone()), Some(services.clone()));
    index_php(&php, "/project/Slot.php", SLOT);
    index_php(
        &php,
        "/project/Teaser.php",
        r"<?php namespace Plugin; class TeaserStruct { public string $title; }",
    );
    let parsed = file("/project/TeaserResolver.php", RESOLVER);
    twig.index(&parsed).unwrap();
    php.index(&parsed).unwrap();
    services.set(TEASER_SERVICE);
    let source = r"{# @var slot \Shopware\Core\Content\Cms\Aggregate\CmsSlot\CmsSlotEntity #}
{# @var other \Shopware\Core\Content\Cms\Aggregate\CmsSlot\CmsSlotEntity #}
{% if slot.type == 'my-teaser' %}
    {{ slot.data }}{{ slot.data.title }}{{ other.data }}
{% else %}{{ slot.data }}{% endif %}
{% if slot.type is not same as('my-teaser') %}{{ slot.data }}{% else %}{{ slot.data.title }}{% endif %}
{% if 'my-teaser' === slot.type and enabled %}{{ slot.data.title }}{% endif %}
{% if slot.type == 'my-teaser' or enabled %}{{ slot.data }}{% endif %}
{% if slot.type == expected %}{{ slot.data }}{% endif %}
{% set tested = slot.type == 'my-teaser' %}
{% if tested %}{{ slot.data.title }}{% set slot = other %}{{ slot.data }}{% endif %}
{{ slot.data }}";
    let base = r"App\BaseStruct";
    assert_eq!(
        printed(&php, &twig, "/project/templates/unknown.html.twig", source),
        [
            r"Plugin\TeaserStruct",
            "string",
            base,
            base,
            base,
            "string",
            "string",
            base,
            base,
            "string",
            base,
            base
        ]
    );
    twig.close().unwrap();
    php.close().unwrap();
}
