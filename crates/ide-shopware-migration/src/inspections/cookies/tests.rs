use std::sync::Arc;

use swlsp_lsp::{Context, DocumentSnapshot, FixPresentation, Inspection};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_php_project::Version;
use swlsp_shopware::{ResolvedVersion, VersionSource};
use swlsp_store::{Indexer, ParsedFile};
use swlsp_symfony::ServiceIndex;
use swlsp_uriutil::file_uri;
use tempfile::TempDir;

use super::{COOKIE_PROVIDER_FIX_ID, new_cookie_provider};
use crate::inspections::test_support::{
    StaticDocumentResolver, assert_no_new_parse_errors, document, fix_context, inspect,
    quick_fix_with_id,
};

const PHP_PATH: &str = "/project/src/CookieProvider.php";
const XML_PATH: &str = "/project/src/Resources/config/services.xml";
const YAML_PATH: &str = "/project/src/Resources/config/services.yaml";
const PHP_SERVICES_PATH: &str = "/project/src/Resources/config/services.php";

const XML: &str = r#"<container>
    <services>
        <service id="Acme\CookieProvider"
                 decorates="Shopware\Storefront\Framework\Cookie\CookieProviderInterface">
            <argument type="service" id="Acme\CookieProvider.inner"/>
        </service>
    </services>
</container>
"#;
const XML_LISTENER: &str = r#"<container>
    <services>
        <service id="Acme\CookieProvider">
            <tag name="kernel.event_listener"/>
        </service>
    </services>
</container>
"#;

struct Fixture {
    _dir: TempDir,
    inspection: Arc<dyn Inspection>,
    services: (&'static str, String),
}

/// What the fix makes of the class and its service file.
struct Converted {
    class: String,
    services: String,
    presentation: FixPresentation,
}

impl Fixture {
    fn new(version: Option<(i64, i64, i64)>, path: &'static str, services: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let index = ServiceIndex::new("/project", dir.path(), None).unwrap();
        index
            .index(&ParsedFile::new(path, services.as_bytes().to_vec()))
            .unwrap();
        let version = version.map_or_else(ResolvedVersion::default, |(major, minor, patch)| {
            ResolvedVersion {
                version: Version::new(major, minor, patch),
                source: VersionSource::Explicit,
                known: true,
            }
        });
        Self {
            _dir: dir,
            inspection: new_cookie_provider(Arc::new(index), version),
            services: (path, services.to_owned()),
        }
    }

    /// The severity of the one finding and whether it has a quick fix.
    fn finding(&self, class: &str) -> Option<(DiagnosticSeverity, bool)> {
        let document = document(&file_uri(PHP_PATH), class);
        let problems = inspect(self.inspection.as_ref(), &document);
        assert!(problems.len() < 2, "{problems:?}");
        problems.first().map(|problem| {
            assert_eq!(
                problem.id.as_str(),
                "shopware.migration.cookie_provider.event"
            );
            assert_eq!(&document.source()[problem.range], "CookieProvider");
            (
                problem.severity.unwrap_or(DiagnosticSeverity::WARNING),
                !problem.fixes.is_empty(),
            )
        })
    }

    fn try_convert(&self, class: &str, current_services: &str) -> Result<Converted, String> {
        let document = document(&file_uri(PHP_PATH), class);
        let problems = inspect(self.inspection.as_ref(), &document);
        let [problem] = problems.as_slice() else {
            panic!("expected one finding: {problems:?}");
        };
        let bound = problem.fixes.first().expect("a quick fix");
        let services_uri = file_uri(self.services.0);
        let services = crate::inspections::test_support::document(&services_uri, current_services);
        let resolver = StaticDocumentResolver(
            [(
                services_uri.clone(),
                DocumentSnapshot {
                    document: services.clone(),
                    version: Some(1),
                },
            )]
            .into(),
        );
        let fix = quick_fix_with_id(self.inspection.as_ref(), COOKIE_PROVIDER_FIX_ID);
        let context = fix_context(&document, problem, bound, Some(Arc::new(resolver)));
        let presentation = fix
            .present(&Context::background(), &context)
            .unwrap()
            .expect("the fix is offered");
        let plan = fix
            .as_rewrite()
            .unwrap()
            .build(&Context::background(), &context)
            .map_err(|error| error.to_string())?;
        let mut converted = Converted {
            class: class.to_owned(),
            services: current_services.to_owned(),
            presentation,
        };
        for plan in &plan.documents {
            let updated = plan.apply().unwrap();
            if plan.uri == services_uri {
                assert_no_new_parse_errors(&services, &updated, "services");
                converted.services = updated;
            } else {
                assert_no_new_parse_errors(&document, &updated, "class");
                converted.class = updated;
            }
        }
        Ok(converted)
    }

    fn convert(&self, class: &str) -> Converted {
        self.try_convert(class, &self.services.1).unwrap()
    }
}

fn xml() -> Fixture {
    Fixture::new(Some((6, 7, 3)), XML_PATH, XML)
}

/// A decorator with this body of `getCookieGroups()`.
fn provider(body: &str) -> String {
    class_with("", body)
}

fn class_with(members: &str, body: &str) -> String {
    format!(
        r"<?php

namespace Acme;

use Shopware\Storefront\Framework\Cookie\CookieProviderInterface;

class CookieProvider implements CookieProviderInterface
{{
{members}    public function __construct(private readonly CookieProviderInterface $inner)
    {{
    }}

    public function getCookieGroups(): array
    {{
{body}    }}
}}
"
    )
}

/// The body of the listener that [`provider`] becomes.
fn listener_body(body: &str) -> String {
    let class = xml().convert(&provider(body)).class;
    let (head, rest) = class
        .split_once("    public function __invoke(CookieGroupCollectEvent $event): void\n    {\n")
        .unwrap_or_else(|| panic!("no listener in {class}"));
    assert!(head.ends_with("class CookieProvider\n{\n"), "{head}");
    rest.strip_suffix("    }\n}\n")
        .expect("one method")
        .to_owned()
}

const MERGE_ONE: &str = "        return array_merge($this->inner->getCookieGroups(), [
            ['snippet_name' => 'acme.name', 'cookie' => 'acme', 'value' => '1', 'expiration' => '30'],
        ]);
";

#[test]
fn a_merged_cookie_becomes_a_listener_and_its_service_loses_the_decoration() {
    let converted = xml().convert(&provider(MERGE_ONE));
    assert_eq!(
        converted.class,
        r"<?php

namespace Acme;

use Shopware\Core\Content\Cookie\Event\CookieGroupCollectEvent;
use Shopware\Core\Content\Cookie\Struct\CookieGroup;

class CookieProvider
{
    public function __invoke(CookieGroupCollectEvent $event): void
    {
        $cookieGroup = new CookieGroup('acme.name');
        $cookieGroup->setCookie('acme');
        $cookieGroup->value = '1';
        $cookieGroup->expiration = 30;
        $event->cookieGroupCollection->add($cookieGroup);
    }
}
"
    );
    assert_eq!(converted.services, XML_LISTENER);
    assert!(!converted.presentation.preferred);
}

#[test]
fn the_supported_versions_decide_between_a_warning_a_hint_and_silence() {
    let class = provider(MERGE_ONE);
    for (version, severity) in [
        (Some((6, 7, 3)), Some(DiagnosticSeverity::WARNING)),
        (Some((6, 8, 0)), Some(DiagnosticSeverity::WARNING)),
        (Some((6, 7, 2)), Some(DiagnosticSeverity::HINT)),
        (Some((6, 7, 0)), Some(DiagnosticSeverity::HINT)),
        (Some((6, 6, 10)), None),
        (None, None),
    ] {
        let finding = Fixture::new(version, XML_PATH, XML).finding(&class);
        assert_eq!(finding, severity.map(|it| (it, true)), "{version:?}");
    }
    let title = |version| {
        Fixture::new(Some(version), XML_PATH, XML)
            .convert(&class)
            .presentation
            .title
    };
    assert!(title((6, 7, 0)).ends_with("(requires Shopware 6.7.3)"));
    assert!(!title((6, 7, 3)).contains("requires"));
}

#[test]
fn a_loop_that_extends_a_named_group_becomes_a_lookup() {
    let expected = "        $cookieEntries = $event->cookieGroupCollection->get('cookie.groupRequired')?->getEntries();

        $cookieEntry = new CookieEntry('acme');
        $cookieEntry->name = 'acme.name';
        $cookieEntries?->add($cookieEntry);
";
    for body in [
        "        $groups = $this->inner->getCookieGroups();

        foreach ($groups as &$group) {
            if ($group['snippet_name'] === 'cookie.groupRequired') {
                $group['entries'][] = ['snippet_name' => 'acme.name', 'cookie' => 'acme'];
                break;
            }
        }
        unset($group); // the reference

        return $groups;
",
        "        $groups = $this->inner->getCookieGroups();

        foreach ($groups as $index => $group) {
            if (($group['snippet_name'] ?? null) !== 'cookie.groupRequired') {
                continue;
            }

            $groups[$index]['entries'][] = ['snippet_name' => 'acme.name', 'cookie' => 'acme'];
        }

        return $groups;
",
    ] {
        assert_eq!(listener_body(body), expected, "{body}");
    }
}

#[test]
fn a_group_added_when_the_loop_finds_none_is_the_fallback() {
    let body = "        $groups = $this->inner->getCookieGroups();

        foreach ($groups as &$group) {
            if ($group['snippet_name'] !== 'cookie.groupStatistical') {
                continue;
            }

            $group['entries'] = array_merge($group['entries'], [['snippet_name' => 'acme.name', 'cookie' => 'acme']]);

            return $groups;
        }

        return array_merge($groups, [[
            'snippet_name' => 'acme.group',
            'entries' => [['snippet_name' => 'acme.name', 'cookie' => 'acme']],
        ]]);
";
    assert_eq!(
        listener_body(body),
        "        $cookieGroup = $event->cookieGroupCollection->get('cookie.groupStatistical');
        if ($cookieGroup === null) {
            $cookieGroup = new CookieGroup('acme.group');
            $cookieGroup->setEntries(new CookieEntryCollection());
            $event->cookieGroupCollection->add($cookieGroup);
        }

        $cookieEntry = new CookieEntry('acme');
        $cookieEntry->name = 'acme.name';
        $cookieGroup->getEntries()?->add($cookieEntry);
"
    );
}

#[test]
fn a_group_with_entries_extends_the_group_of_that_name() {
    let body = "        $groups = $this->inner->getCookieGroups();
        $groups[] = [
            'snippet_name' => 'acme.group',
            'snippet_description' => 'acme.description',
            'isRequired' => true,
            'entries' => [
                ['snippet_name' => 'acme.a', 'cookie' => 'a', 'expiration' => 1, 'hidden' => true],
                ['snippet_name' => 'acme.b', 'cookie' => 'b', 'value' => 1],
            ],
        ];

        return $groups;
";
    assert_eq!(
        listener_body(body),
        "        $cookieGroup = $event->cookieGroupCollection->get('acme.group');
        if ($cookieGroup === null) {
            $cookieGroup = new CookieGroup('acme.group');
            $cookieGroup->setEntries(new CookieEntryCollection());
            $event->cookieGroupCollection->add($cookieGroup);
        }
        $cookieGroup->isRequired = true;
        $cookieGroup->description = 'acme.description';

        $cookieEntry = new CookieEntry('a');
        $cookieEntry->name = 'acme.a';
        $cookieEntry->expiration = 1;
        $cookieEntry->hidden = true;
        $cookieGroup->getEntries()?->add($cookieEntry);

        $cookieEntry = new CookieEntry('b');
        $cookieEntry->name = 'acme.b';
        $cookieEntry->value = '1';
        $cookieGroup->getEntries()?->add($cookieEntry);
"
    );
}

#[test]
fn conditions_other_dependencies_and_public_constants_are_kept() {
    let class = r"<?php

namespace Acme;

use Shopware\Core\System\SystemConfig\SystemConfigService;
use Shopware\Storefront\Framework\Cookie\CookieProviderInterface;

class CookieProvider implements CookieProviderInterface
{
    public const NAME = 'acme';
    private const COOKIE = [
        'snippet_name' => 'acme.name',
        'cookie' => self::NAME,
    ];

    private CookieProviderInterface $inner;
    private SystemConfigService $config;

    /**
     * @param CookieProviderInterface $inner
     * @param SystemConfigService $config
     */
    public function __construct(CookieProviderInterface $inner, SystemConfigService $config)
    {
        $this->inner = $inner;
        $this->config = $config;
    }

    public function getCookieGroups(): array
    {
        $groups = $this->inner->getCookieGroups();

        // Only with an account.
        if (!$this->config->get('Acme.config.account')) {
            return $groups;
        }

        return [...$groups, self::COOKIE];
    }
}
";
    let services = XML.replace(
        "\n        </service>",
        "\n            <argument type=\"service\" id=\"config\"/>\n        </service>",
    );
    let converted = Fixture::new(Some((6, 7, 3)), XML_PATH, &services).convert(class);
    assert_eq!(
        converted.class,
        r"<?php

namespace Acme;

use Shopware\Core\System\SystemConfig\SystemConfigService;
use Shopware\Core\Content\Cookie\Event\CookieGroupCollectEvent;
use Shopware\Core\Content\Cookie\Struct\CookieGroup;

class CookieProvider
{
    public const NAME = 'acme';

    private SystemConfigService $config;

    /**
     * @param SystemConfigService $config
     */
    public function __construct(SystemConfigService $config)
    {
        $this->config = $config;
    }

    public function __invoke(CookieGroupCollectEvent $event): void
    {
        // Only with an account.
        if (!$this->config->get('Acme.config.account')) {
            return;
        }

        $cookieGroup = new CookieGroup('acme.name');
        $cookieGroup->setCookie(self::NAME);
        $event->cookieGroupCollection->add($cookieGroup);
    }
}
"
    );
    assert_eq!(
        converted.services,
        r#"<container>
    <services>
        <service id="Acme\CookieProvider">
            <argument type="service" id="config"/>
            <tag name="kernel.event_listener"/>
        </service>
    </services>
</container>
"#
    );
}

#[test]
fn methods_that_do_more_than_add_cookies_have_no_fix() {
    let fixture = xml();
    for body in [
        // Removes, replaces or reorders groups.
        "        return array_reverse($this->inner->getCookieGroups());\n",
        "        $groups = $this->inner->getCookieGroups();\n        unset($groups[0]);\n        return $groups;\n",
        "        return array_merge([['snippet_name' => 'a', 'cookie' => 'a']], $this->inner->getCookieGroups());\n",
        "        return [['snippet_name' => 'a', 'cookie' => 'a']];\n",
        // Addresses a group by its position.
        "        $groups = $this->inner->getCookieGroups();\n        $groups[0]['entries'][] = ['snippet_name' => 'a', 'cookie' => 'a'];\n        return $groups;\n",
        // Values that are only known at runtime.
        "        return array_merge($this->inner->getCookieGroups(), $this->cookies());\n",
        // Adds nothing.
        "        return $this->inner->getCookieGroups();\n",
        "",
    ] {
        assert_eq!(
            fixture.finding(&provider(body)),
            Some((DiagnosticSeverity::WARNING, false)),
            "{body}"
        );
    }
}

#[test]
fn classes_whose_interface_others_rely_on_have_no_fix() {
    let fixture = xml();
    let class = provider(MERGE_ONE);
    for changed in [
        class.replace("class CookieProvider", "abstract class CookieProvider"),
        class.replace(
            "CookieProvider implements",
            "CookieProvider extends Base implements",
        ),
        class_with("    use Helper;\n\n", MERGE_ONE),
        class_with(
            "    public function __invoke(): void\n    {\n    }\n\n",
            MERGE_ONE,
        ),
        // Uses the decorated service elsewhere.
        class_with(
            "    public function inner(): CookieProviderInterface\n    {\n        return $this->inner;\n    }\n\n",
            MERGE_ONE,
        ),
        // Already handles the event in newer versions.
        class_with(
            "    public function handle(\\Shopware\\Core\\Content\\Cookie\\Event\\CookieGroupCollectEvent $event): void\n    {\n    }\n\n",
            MERGE_ONE,
        ),
    ] {
        assert_eq!(
            fixture.finding(&changed),
            Some((DiagnosticSeverity::WARNING, false)),
            "{changed}"
        );
    }
}

#[test]
fn only_real_providers_of_extensions_are_reported() {
    let fixture = xml();
    let class = provider(MERGE_ONE);
    for changed in [
        // Another interface of that name.
        class.replace("Shopware\\Storefront\\Framework\\Cookie\\", "Acme\\"),
        class.replace(" implements CookieProviderInterface", ""),
        class.replace(
            "namespace Acme;",
            "namespace Shopware\\Storefront\\Framework\\Cookie;",
        ),
    ] {
        assert_eq!(fixture.finding(&changed), None, "{changed}");
    }
    for uri in [
        "file:///project/vendor/acme/src/CookieProvider.php",
        "file:///project/tests/CookieProviderTest.php",
    ] {
        let document = document(uri, &class);
        assert!(inspect(fixture.inspection.as_ref(), &document).is_empty());
    }
}

#[test]
fn a_class_without_a_decorating_service_has_no_fix() {
    let services =
        "<container><services><service id=\"Acme\\CookieProvider\"/></services></container>";
    let finding = Fixture::new(Some((6, 7, 3)), XML_PATH, services).finding(&provider(MERGE_ONE));
    assert_eq!(finding, Some((DiagnosticSeverity::WARNING, false)));
}

#[test]
fn a_service_file_changed_since_the_finding_fails_the_fix() {
    let error = xml()
        .try_convert(&provider(MERGE_ONE), XML_LISTENER)
        .err()
        .expect("the service is no decorator anymore");
    assert!(error.contains("no longer registers"), "{error}");
}

#[test]
fn xml_definitions_the_fix_cannot_read_are_left_alone() {
    for services in [
        XML.replace("<service id", "<service parent=\"base\" id"),
        XML.replace("type=\"service\" id", "index=\"0\" type=\"service\" id"),
        XML.replace("Acme\\CookieProvider.inner", "other"),
    ] {
        let fixture = Fixture::new(Some((6, 7, 3)), XML_PATH, &services);
        assert!(
            fixture
                .try_convert(&provider(MERGE_ONE), &services)
                .is_err(),
            "{services}"
        );
    }
}

#[test]
fn autowired_xml_services_only_swap_the_decoration_for_the_tag() {
    let services = "<container><services>
    <defaults autowire=\"true\"/>
    <service id=\"Acme\\CookieProvider\" decorates=\"Shopware\\Storefront\\Framework\\Cookie\\CookieProviderInterface\" decoration-priority=\"5\"/>
</services></container>
";
    let converted = Fixture::new(Some((6, 7, 3)), XML_PATH, services).convert(&provider(MERGE_ONE));
    assert_eq!(
        converted.services,
        "<container><services>
    <defaults autowire=\"true\"/>
    <service id=\"Acme\\CookieProvider\">
        <tag name=\"kernel.event_listener\"/>
    </service>
</services></container>
"
    );
}

#[test]
fn yaml_services_are_registered_as_listeners() {
    for (before, after) in [
        (
            "    decorates: Shopware\\Storefront\\Framework\\Cookie\\CookieProviderInterface
    arguments: ['@.inner']
",
            "    tags: ['kernel.event_listener']
",
        ),
        (
            "    decorates: 'Shopware\\Storefront\\Framework\\Cookie\\CookieProviderInterface'
    decoration_inner_name: acme.old
    arguments:
      - '@acme.old'
      - '@config'
    tags:
      - 'acme.tag'
",
            "    arguments:
      - '@config'
    tags:
      - 'acme.tag'
      - 'kernel.event_listener'
",
        ),
        (
            "    decorates: Shopware\\Storefront\\Framework\\Cookie\\CookieProviderInterface
    arguments:
      $config: '@config'
      $inner: '@Acme\\CookieProvider.inner'
",
            "    tags: ['kernel.event_listener']
    arguments:
      $config: '@config'
",
        ),
    ] {
        let file =
            |body: &str| format!("services:\n  Acme\\CookieProvider:\n{body}\n  Acme\\Other: ~\n");
        let fixture = Fixture::new(Some((6, 7, 3)), YAML_PATH, &file(before));
        let converted = fixture.convert(&provider(MERGE_ONE));
        assert_eq!(converted.services, file(after));
    }
}

#[test]
fn php_services_are_registered_as_listeners() {
    for (before, after) in [
        (
            "
        ->decorate(CookieProviderInterface::class)
        ->args([service('.inner')])",
            "
        ->tag('kernel.event_listener')",
        ),
        (
            "
        ->args([
            service('.inner'),
            service('config'),
        ])
        ->decorate(CookieProviderInterface::class, null, 5)",
            "
        ->args([
            service('config'),
        ])
        ->tag('kernel.event_listener')",
        ),
        (
            "
        ->decorate(CookieProviderInterface::class)
        ->arg('$inner', service('.inner'))
        ->arg('$config', service('config'))",
            "
        ->tag('kernel.event_listener')
        ->arg('$config', service('config'))",
        ),
    ] {
        let file = |import: &str, calls: &str| {
            format!(
                "<?php

use Acme\\CookieProvider;
{import}use Symfony\\Component\\DependencyInjection\\Loader\\Configurator\\ContainerConfigurator;
use function Symfony\\Component\\DependencyInjection\\Loader\\Configurator\\service;

return static function (ContainerConfigurator $container): void {{
    $services = $container->services();
    $services->set(CookieProvider::class){calls};
    $services->set('acme.other')->args([service('config')]);
}};
"
            )
        };
        let import = "use Shopware\\Storefront\\Framework\\Cookie\\CookieProviderInterface;\n";
        let fixture = Fixture::new(Some((6, 7, 3)), PHP_SERVICES_PATH, &file(import, before));
        let converted = fixture.convert(&provider(MERGE_ONE));
        assert_eq!(converted.services, file("", after));
    }
}

#[test]
fn a_decorator_attribute_becomes_a_listener_attribute() {
    let class = provider(MERGE_ONE)
        .replace(
            "use Shopware\\Storefront",
            "use Symfony\\Component\\DependencyInjection\\Attribute\\AsDecorator;\nuse Shopware\\Storefront",
        )
        .replace(
            "\nclass ",
            "\n#[AsDecorator(CookieProviderInterface::class)]\nclass ",
        );
    let services = |autoconfigure: bool| {
        format!(
            "services:\n  Acme\\CookieProvider:\n    autowire: true\n    autoconfigure: {autoconfigure}\n"
        )
    };
    let converted = Fixture::new(Some((6, 7, 3)), YAML_PATH, &services(true)).convert(&class);
    assert!(
        converted
            .class
            .contains("\n#[AsEventListener]\nclass CookieProvider\n{"),
        "{}",
        converted.class
    );
    assert!(
        converted
            .class
            .contains("use Symfony\\Component\\EventDispatcher\\Attribute\\AsEventListener;")
            && !converted.class.contains("AsDecorator"),
        "{}",
        converted.class
    );
    assert_eq!(converted.services, services(true));

    // Without autoconfiguration Symfony ignores the listener attribute.
    let finding = Fixture::new(Some((6, 7, 3)), YAML_PATH, &services(false)).finding(&class);
    assert_eq!(finding, Some((DiagnosticSeverity::WARNING, false)));
}
