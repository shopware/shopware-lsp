//! Audits the inputs inspections declare (`ProblemAnalyzer::input_revision`).
//!
//! A refresh reuses an inspection's diagnostics while its declared input
//! revision is unchanged, so a declaration missing an input leaves stale
//! diagnostics. This test changes one indexed file at a time and requires
//! every inspection whose revision did not change to report exactly what it
//! reported before. It catches an undeclared input as long as the fixture
//! exercises it; extend the fixture and the changes when declaring a new
//! input. A change only proves a declaration when it advances that input
//! alone: editing a PHP file also advances the PHP input, so each index fed
//! by other files (translations, snippets, Twig) gets its own non-PHP edit.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use swlsp_lsp::{Context, InspectionAudit, Server};

use super::support::{TestClient, file_uri, write_file};
use crate::workspace_factory_in;

const CONSUMER: &str = r#"<?php
namespace Acme;

use Psr\Container\ContainerInterface;
use Symfony\Component\Console\Application;
use Symfony\Contracts\EventDispatcher\EventDispatcherInterface;
use Symfony\Contracts\Translation\TranslatorInterface;

class Consumer
{
    public function __construct(
        #[\Symfony\Component\DependencyInjection\Attribute\Autowire(service: 'acme.greeter')]
        private object $greeter,
        private ContainerInterface $container,
        private Application $console,
        private EventDispatcherInterface $events,
        private TranslatorInterface $translator,
    ) {}

    #[\Symfony\Component\Routing\Attribute\Route(path: '/api/data', defaults: ['_acl' => ['acme_data:read']])]
    public function run(): string
    {
        $this->container->get('acme.greeter')->greet();
        $this->console->find('acme:hello');
        $this->events->dispatch(new \stdClass(), 'acme.ready');
        return $this->translator->trans('acme.title');
    }
}
"#;

const PAGE: &str = r#"{% import 'storefront/macros.html.twig' as macros %}
{% block acme_page %}
    {{ macros.badge('x') }}
    {{ 'acme.snippet'|trans }}
    {{ 'acme.title'|trans }}
    {{ asset('bundles/acme/logo.svg') }}
    {{ path('acme.page') }}
    {% include 'storefront/part.html.twig' %}
{% endblock %}
"#;

/// Outside `src`, whose Shopware constraint one of the changes lowers.
const COOKIE_PROVIDER: &str = r"<?php
namespace Acme;

use Shopware\Storefront\Framework\Cookie\CookieProviderInterface;

class CookieProvider implements CookieProviderInterface
{
    public function __construct(private CookieProviderInterface $inner) {}

    public function getCookieGroups(): array
    {
        return array_merge($this->inner->getCookieGroups(), [['snippet_name' => 'acme.name', 'cookie' => 'acme']]);
    }
}
";

/// The indexed files, their initial content (`None`: created by the change)
/// and the version each change writes.
const CHANGES: [(&str, Option<&str>, &str); 19] = [
    (
        "src/composer.json",
        None,
        r#"{"require":{"shopware/core":"~6.4.0"}}"#,
    ),
    (
        "src/Storefront/Resources/snippet/storefront.en-GB.json",
        None,
        r#"{"checkout":{"label":"Shopware"}}"#,
    ),
    (
        "src/Resources/app/administration/src/main.ts",
        None,
        "export default {};",
    ),
    (
        "src/Resources/app/administration/src/acl/index.js",
        Some(
            "Shopware.Service('privileges').addPrivilegeMappingEntry({key:'acme',roles:{viewer:{privileges:['acme_data_profile:read']}}});",
        ),
        "Shopware.Service('privileges').addPrivilegeMappingEntry({key:'acme',roles:{viewer:{privileges:['acme_data:read']}}});",
    ),
    (
        "src/Migration/Migration1700000002.php",
        None,
        r"<?php class Migration1700000002 extends \Shopware\Core\Framework\Migration\MigrationStep { public function getCreationTimestamp(): int { return 1700000002; } }",
    ),
    (
        "src/Resources/config/services.xml",
        Some("<container><services/></container>\n"),
        "<container><services><service id=\"acme.greeter\" class=\"Acme\\Greeter\"/><service id=\"Acme\\CookieProvider\" decorates=\"Shopware\\Storefront\\Framework\\Cookie\\CookieProviderInterface\"><argument type=\"service\" id=\".inner\"/></service></services></container>\n",
    ),
    (
        "src/Greeter.php",
        Some("<?php\nnamespace Acme;\nclass Greeter {}\n"),
        "<?php\nnamespace Acme;\nclass Greeter { public function greet(): string { return ''; } }\n",
    ),
    (
        "src/Command/HelloCommand.php",
        Some(
            "<?php\nnamespace Acme\\Command;\n#[\\Symfony\\Component\\Console\\Attribute\\AsCommand('acme:other')]\nclass HelloCommand {}\n",
        ),
        "<?php\nnamespace Acme\\Command;\n#[\\Symfony\\Component\\Console\\Attribute\\AsCommand('acme:hello')]\nclass HelloCommand {}\n",
    ),
    (
        "src/Resources/translations/messages.en.yaml",
        Some("acme:\n  other: Other\n"),
        "acme:\n  title: Title\n",
    ),
    (
        "src/Resources/snippet/en_GB/messages.en-GB.json",
        Some("{\"acme\": {\"other\": \"Other\"}}\n"),
        "{\"acme\": {\"snippet\": \"Snippet\"}}\n",
    ),
    (
        "src/Resources/views/storefront/macros.html.twig",
        Some("{% macro other() %}{% endmacro %}\n"),
        "{% macro badge(label) %}{{ label }}{% endmacro %}\n",
    ),
    ("src/Resources/public/logo.svg", None, "<svg/>\n"),
    (
        "src/Resources/config/routes.yaml",
        Some("acme.other:\n  path: /other\n  controller: Acme\\Consumer::run\n"),
        "acme.page:\n  path: /page\n  controller: Acme\\Consumer::run\n",
    ),
    (
        "src/Resources/views/storefront/part.html.twig",
        None,
        "<p>part</p>\n",
    ),
    (
        "src/Resources/app/storefront/src/scss/variables.scss",
        None,
        "$acme-color: red;\n",
    ),
    (
        "src/Resources/app/storefront/src/scss/mixins.scss",
        Some("@mixin acme-badge($color) {}\n"),
        "@mixin acme-badge($color: red) {}\n",
    ),
    (
        "src/Resources/app/storefront/src/scss/_created.scss",
        None,
        ".acme-created { color: red; }\n",
    ),
    (
        "src/Resources/app/storefront/src/scss/functions.scss",
        Some("@function acme-gap($size) { @return $size; }\n"),
        "@function acme-gap($size: 1px) { @return $size; }\n",
    ),
    // The Administration index: a replaced component is reported once its
    // registration carries a deprecation note.
    (
        "src/Resources/app/administration/src/component/sw-switch-field/index.js",
        Some("Component.register('sw-switch-field', {});\n"),
        "/**\n * @deprecated tag:v6.8.0 - Will be removed, use mt-switch instead.\n */\nComponent.register('sw-switch-field', {});\n",
    ),
];

fn audit(server: &Server, uris: &[String]) -> HashMap<(String, String), InspectionAudit> {
    let ctx = Context::background();
    uris.iter()
        .flat_map(|uri| {
            server
                .audit_inspections(&ctx, uri)
                .into_iter()
                .map(|audit| ((uri.clone(), audit.id.clone()), audit))
        })
        .collect()
}

/// How long no input revision may move before an index run counts as done.
const QUIET_PERIOD: Duration = Duration::from_millis(500);

/// Audits until a declared input revision differs from `previous`.
fn wait_for_index_change(
    server: &Server,
    uris: &[String],
    previous: &HashMap<(String, String), InspectionAudit>,
) -> Option<HashMap<(String, String), InspectionAudit>> {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        let current = audit(server, uris);
        let advanced = current.iter().any(|(key, now)| {
            now.input_revision.is_some()
                && previous
                    .get(key)
                    .is_some_and(|before| before.input_revision != now.input_revision)
        });
        if advanced {
            // The scanner run publishes in stages, and a slow machine can
            // pause between them: return once no revision moved for a while.
            let mut settled = current;
            let mut quiet_since = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(50));
                let next = audit(server, uris);
                let same = next.len() == settled.len()
                    && next.iter().all(|(key, audit)| {
                        settled
                            .get(key)
                            .is_some_and(|other| other.input_revision == audit.input_revision)
                    });
                settled = next;
                if !same {
                    quiet_since = Instant::now();
                }
                if quiet_since.elapsed() >= QUIET_PERIOD || Instant::now() >= deadline {
                    return Some(settled);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    None
}

fn open(client: &TestClient, root: &Path, relative: &str) -> String {
    let path = root.join(relative);
    let uri = file_uri(&path);
    client.open(&uri, 1, &std::fs::read_to_string(&path).unwrap());
    uri
}

#[test]
fn inspections_declaring_inputs_report_the_same_while_their_revision_is_unchanged() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"name":"acme/plugin","type":"shopware-platform-plugin","require":{"shopware/core":"6.7.0.0"},"autoload":{"psr-4":{"Acme\\":"src/"}},"extra":{"shopware-plugin-class":"Acme\\AcmePlugin"}}"#,
    );
    write_file(
        root,
        "src/AcmePlugin.php",
        "<?php\nnamespace Acme;\nclass AcmePlugin {}\n",
    );
    write_file(root, "src/Consumer.php", CONSUMER);
    write_file(root, "lib/CookieProvider.php", COOKIE_PROVIDER);
    write_file(root, "Other.php", "<?php readonly class Other {}");
    write_file(
        root,
        ".shopware-extension.yml",
        "validation:\n  store_compliance: true\n",
    );
    write_file(
        root,
        "src/Resources/snippet/acme.en-GB.json",
        r#"{"checkout":{"label":"Pay"}}"#,
    );
    for timestamp in [1700000000, 1700000001] {
        write_file(
            root,
            &format!("src/Migration/Migration{timestamp}.php"),
            &format!(
                r"<?php class Migration{timestamp} extends \Shopware\Core\Framework\Migration\MigrationStep {{ public function getCreationTimestamp(): int {{ return {timestamp}; }} }}"
            ),
        );
    }
    // Missing services are only judged against a compiled container.
    write_file(
        root,
        "var/cache/dev/App_KernelDevDebugContainer.xml",
        "<container><services/></container>\n",
    );
    write_file(
        root,
        "src/Resources/app/storefront/src/scss/base.scss",
        "@import 'created';\n@mixin media-breakpoint-up($name) {}\n.acme { @extend .acme-created; color: $acme-color; @include acme-badge; gap: acme-gap(); }\n",
    );
    write_file(root, "src/Resources/views/storefront/page.html.twig", PAGE);
    write_file(
        root,
        "src/Resources/app/administration/src/view.html.twig",
        "<sw-switch-field />\n",
    );
    for (path, before, _) in CHANGES {
        if let Some(before) = before {
            write_file(root, path, before);
        }
    }

    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let uris = [
        open(&client, root, "src/Consumer.php"),
        open(&client, root, "Other.php"),
        open(&client, root, "lib/CookieProvider.php"),
        open(&client, root, "composer.json"),
        open(&client, root, "src/Resources/snippet/acme.en-GB.json"),
        open(&client, root, "src/Migration/Migration1700000000.php"),
        open(
            &client,
            root,
            "src/Resources/views/storefront/page.html.twig",
        ),
        open(&client, root, "src/Resources/config/services.xml"),
        open(
            &client,
            root,
            "src/Resources/app/storefront/src/scss/base.scss",
        ),
        open(&client, root, "composer.json"),
        open(
            &client,
            root,
            "src/Resources/app/administration/src/view.html.twig",
        ),
    ];
    let uri_refs: Vec<&str> = uris.iter().map(String::as_str).collect();
    client.wait_diagnostics(&uri_refs);

    let mut previous = audit(&server, &uris);
    let page = file_uri(&root.join("src/Resources/views/storefront/page.html.twig"));
    let snippets = (page.clone(), "shopware.snippet".to_owned());
    let translations = (page, "symfony.translation".to_owned());
    // Each missing key belongs to one inspection, even with both catalogues present.
    assert_eq!(previous[&snippets].diagnostics.len(), 2);
    assert!(previous[&translations].diagnostics.is_empty());
    // Every inspection declares its inputs, so refreshes can skip documents.
    let undeclared: Vec<&(String, String)> = previous
        .iter()
        .filter(|(_, audit)| audit.input_revision.is_none())
        .map(|(key, _)| key)
        .collect();
    assert!(
        undeclared.is_empty(),
        "inspections without inputs: {undeclared:?}"
    );
    let declared = previous
        .values()
        .filter(|audit| audit.input_revision.is_some())
        .count();
    assert!(declared > 10, "only {declared} declared inspections ran");
    let mut changed_results = 0;
    let mut changed_inspections = HashSet::new();
    for (path, _, after) in CHANGES {
        write_file(root, path, after);
        // The watcher reindexes the file. Documents whose declared inputs
        // did not change are not republished, so wait for the index change
        // itself: some declared revision advances once it is committed.
        let current = wait_for_index_change(&server, &uris, &previous)
            .unwrap_or_else(|| panic!("no declared input changed after editing {path}"));
        if path == "src/Resources/translations/messages.en.yaml" {
            let remaining = &current[&snippets].diagnostics;
            assert_eq!(remaining.len(), 1);
            assert!(remaining[0].message.contains("acme.snippet"));
            assert!(current[&translations].diagnostics.is_empty());
        }
        if path == "src/Resources/snippet/en_GB/messages.en-GB.json" {
            assert!(current[&snippets].diagnostics.is_empty());
            assert!(current[&translations].diagnostics.is_empty());
        }
        if path == "src/composer.json" {
            let key = (file_uri(&root.join("Other.php")), "php.semantic".to_owned());
            assert_eq!(previous[&key].input_revision, current[&key].input_revision);
            let key = (
                file_uri(&root.join("src/Consumer.php")),
                "php.semantic".to_owned(),
            );
            assert_ne!(previous[&key].diagnostics, current[&key].diagnostics);
        }
        for (key, now) in &current {
            let Some(before) = previous.get(key) else {
                continue;
            };
            if now.input_revision.is_some() && now.input_revision == before.input_revision {
                assert_eq!(
                    now.diagnostics, before.diagnostics,
                    "{} on {} changed after editing {path} although its declared inputs did not",
                    key.1, key.0
                );
            } else if now.diagnostics != before.diagnostics {
                changed_results += 1;
                changed_inspections.insert(key.1.clone());
            }
        }
        previous = current;
    }
    // The changes must exercise the inputs, or the audit proves nothing.
    for id in [
        "php.semantic",
        "shopware.admin.route_privilege",
        "shopware.snippet_collisions",
        "shopware.migration.cookie_provider",
        "shopware.store_composer",
        "shopware.migration_step.timestamps",
        "scss.mixin",
        "scss.function",
        "scss.import",
        "scss.extend",
    ] {
        assert!(
            changed_inspections.contains(id),
            "no diagnostics changed for {id}"
        );
    }
    assert!(
        changed_results >= CHANGES.len(),
        "only {changed_results} results changed"
    );
    client.shutdown().unwrap();
}

#[test]
fn extensionless_component_import_follows_indexed_snippets() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"name":"acme/plugin","type":"shopware-platform-plugin","require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let component = "src/Resources/app/administration/src/example.js";
    write_file(
        root,
        component,
        r"import en from './snippet/en-GB';
Shopware.Component.register('acme-example', { snippets: { 'en-GB': en } });",
    );
    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let uri = open(&client, root, component);
    client.wait_diagnostics(&[uri.as_str()]);
    let uris = [uri.clone()];
    let key = (uri, "shopware.admin.code_quality".to_owned());
    let mut previous = audit(&server, &uris);
    assert!(previous[&key].input_revision.is_some());
    assert!(previous[&key].diagnostics.is_empty());

    let snippet = "src/Resources/app/administration/src/snippet/en-GB.json";
    for present in [true, false] {
        if present {
            write_file(root, snippet, r#"{"acme":{"title":"Product"}}"#);
        } else {
            std::fs::remove_file(root.join(snippet)).unwrap();
        }
        previous.retain(|k, _| k == &key);
        let current = wait_for_index_change(&server, &uris, &previous)
            .expect("snippet index revision should advance");
        assert_eq!(current[&key].diagnostics.len(), usize::from(present));
        previous = current;
    }
    client.shutdown().unwrap();
}

#[test]
fn admin_dataset_follows_dal_and_manifest_changes() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let manifest = "custom/apps/Acme/manifest.xml";
    write_file(
        root,
        manifest,
        "<manifest><meta><name>Acme</name></meta></manifest>",
    );
    let component = "custom/apps/Acme/Resources/app/administration/src/main.ts";
    write_file(
        root,
        component,
        "import { data } from '@shopware-ag/meteor-admin-sdk';\ndata.get({ id: 'sw-product-detail__product', selectors: ['id'] });\ndata.subscribe('sw-product-detail__product', handler, { selectors: ['id'] });",
    );
    let definition = "src/ProductDefinition.php";
    write_file(root, definition, "<?php");
    let unrelated = "src/Helper.php";
    write_file(root, unrelated, "<?php class Helper {}");
    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let uri = open(&client, root, component);
    client.wait_diagnostics(&[uri.as_str()]);
    let uris = [uri.clone()];
    let key = (uri, "shopware.admin.dataset".to_owned());
    let mut previous = audit(&server, &uris);
    assert!(previous[&key].diagnostics.is_empty());
    let product = "<?php class ProductDefinition extends EntityDefinition {
        public function getEntityName(): string { return 'product'; }
        protected function defineFields(): FieldCollection { return new FieldCollection([new IdField('id','id')]); }
    }";
    let granted = "<manifest><meta><name>Acme</name></meta><permissions><read>product</read></permissions></manifest>";
    for (file, source, count) in [(definition, product, 2), (manifest, granted, 0)] {
        write_file(root, file, source);
        let current = wait_for_index_change(&server, &uris, &previous).expect("index change");
        assert_ne!(current[&key].input_revision, previous[&key].input_revision);
        let diagnostics = &current[&key].diagnostics;
        assert_eq!(diagnostics.len(), count, "after changing {file}");
        if let Some(first) = diagnostics.first() {
            let actions = client.call(
                "textDocument/codeAction",
                json!({
                    "textDocument": {"uri": uris[0]},
                    "range": first.range,
                    "context": {"diagnostics": [first], "only": ["quickfix"]},
                }),
            );
            let actions = actions.as_array().unwrap();
            assert!(
                actions
                    .iter()
                    .any(|a| a["title"] == "Add read permission for 'product'"),
                "{actions:?}"
            );
            assert!(
                !actions
                    .iter()
                    .any(|a| a["title"].as_str().unwrap().starts_with("Fix all"))
            );
        }
        previous = current;
    }
    // Unrelated PHP edits must not invalidate `shopware.admin.dataset`.
    let helper_uri = open(&client, root, unrelated);
    client.wait_diagnostics(&[helper_uri.as_str()]);
    let all_uris = [uris[0].clone(), helper_uri];
    let before_php = audit(&server, &all_uris);
    write_file(
        root,
        unrelated,
        "<?php class Helper { public function ping(): void {} }",
    );
    let after_php =
        wait_for_index_change(&server, &all_uris, &before_php).expect("php index change");
    assert_eq!(
        after_php[&key].input_revision, before_php[&key].input_revision,
        "unrelated PHP edits must not advance shopware.admin.dataset input_revision"
    );
    client.shutdown().unwrap();
}

#[test]
fn twig_app_script_inputs_follow_hook_factory_and_registration_updates() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let path = "src/Script.php";
    let model = r"<?php class OrderHook {
        const HOOK_NAME = 'sample';
        public function getFirst(): string {}
        public static function getServiceIds(): array {return [CartFacadeHookFactory::class];}
    }
    class OtherHook { const HOOK_NAME = 'other'; }
    class CartFacadeHookFactory extends HookServiceFactory {
        public function getName(): string {return 'cart';}
        public function factory(): Cart {}
    }";
    write_file(root, path, model);
    let script = "custom/apps/Demo/Resources/scripts/sample/main.twig";
    write_file(
        root,
        script,
        "{{ hook.first }}\n{{ hook.second }}\n{{ services.cart }}",
    );
    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let uri = open(&client, root, script);
    client.wait_diagnostics(&[uri.as_str()]);
    let member = (uri.clone(), "twig.member.missing".to_owned());
    let service = (uri.clone(), "shopware.app_script".to_owned());
    let uris = [uri];
    let before = audit(&server, &uris);
    assert!(before[&service].diagnostics.is_empty());
    let warnings = &before[&member].diagnostics;
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].range.start.line, 1);
    write_file(
        root,
        path,
        &model
            .replace("getFirst", "getSecond")
            .replace("'cart'", "'newCart'"),
    );
    let after = wait_for_index_change(&server, &uris, &before).expect("hook update");
    for key in [&member, &service] {
        assert_ne!(before[key].input_revision, after[key].input_revision);
    }
    let warnings = &after[&member].diagnostics;
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].range.start.line, 0);
    let warnings = &after[&service].diagnostics;
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].range.start.line, 2);
    // Only the registration changes. The open script and hook classes stay put.
    write_file(
        root,
        "src/Install.php",
        r"<?php $app = [
            'path' => __DIR__ . '/../custom/apps/Demo',
            'scripts' => [['name' => 'sample/main.twig', 'hook' => 'other']],
        ];",
    );
    let mapped = wait_for_index_change(&server, &uris, &after).expect("registration update");
    for key in [&member, &service] {
        assert_ne!(after[key].input_revision, mapped[key].input_revision);
    }
    assert_eq!(mapped[&member].diagnostics.len(), 2);
    let warnings = &mapped[&service].diagnostics;
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].message.contains("hook 'other'"), "{warnings:?}");
    client.shutdown().unwrap();
}

// Twig and Administration criteria should offer the same edit for cover.ulr.
fn check_url_fix(client: &TestClient, uri: &str, source: &str, inspection: &InspectionAudit) {
    assert!(inspection.input_revision.is_some());
    let [problem] = inspection.diagnostics.as_slice() else {
        panic!("{:?}", inspection.diagnostics);
    };
    let start = source.split_once("ulr").unwrap().0.encode_utf16().count() as u32;
    assert_eq!(problem.range.start.character, start);
    assert_eq!(problem.range.end.character, start + 3);
    let actions = client.call(
        "textDocument/codeAction",
        json!({
            "textDocument":{"uri":uri}, "range":problem.range,
            "context":{"diagnostics":[problem],"only":["quickfix"]}
        }),
    );
    let edit = &actions
        .as_array()
        .unwrap()
        .iter()
        .find(|action| action["title"] == "Replace with 'url'")
        .unwrap_or_else(|| panic!("{actions}"))["edit"];
    let replacement = edit["changes"]
        .get(uri)
        .unwrap_or(&edit["documentChanges"][0]["edits"]);
    assert_eq!(replacement[0]["range"], json!(problem.range));
    assert_eq!(replacement[0]["newText"], "url");
}

fn check_live_url_field(
    server: &Server,
    client: &TestClient,
    key: &(String, String),
    target: &str,
    changed: &str,
) -> HashMap<(String, String), InspectionAudit> {
    let uris = std::slice::from_ref(&key.0);
    // The notifications are asynchronous. A request on the consumer also
    // verifies the cached report gets invalidated before the uncached audit.
    let reports_typo = || {
        let result = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":key.0}}),
        );
        result["items"].as_array().unwrap().iter().any(|item| {
            item["message"]
                .as_str()
                .is_some_and(|message| message.contains("'ulr'"))
        })
    };
    let initial = audit(server, uris);
    assert!(initial[key].input_revision.is_some());
    client.open(target, 1, changed);
    assert!(!reports_typo());
    let current = audit(server, uris);
    assert!(current[key].input_revision.is_some());
    assert_ne!(current[key].input_revision, initial[key].input_revision);
    assert!(current[key].diagnostics.is_empty());
    client.close_document(target);
    assert!(reports_typo());
    let restored = audit(server, uris);
    assert!(restored[key].input_revision.is_some());
    assert_ne!(restored[key].input_revision, current[key].input_revision);
    assert_eq!(restored[key].diagnostics.len(), 1);
    restored
}

#[test]
fn script_writer_fields_follow_live_and_indexed_php_changes() {
    use super::twig_app_script_test::repository::{SCRIPT, fixture};
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    let source = "🔎 {% do services.writer.upsert('product', [{cover: {'ulr': link}}]) %}";
    write_file(root, SCRIPT, source);
    let server = super::support::workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let uri = open(&client, root, SCRIPT);
    client.wait_diagnostics(&[uri.as_str()]);
    let uris = [uri.clone()];
    let key = (uri.clone(), "shopware.app_script.writer".to_owned());
    check_url_fix(&client, &uri, source, &audit(&server, &uris)[&key]);
    let media = "src/MediaDefinition.php";
    let target = file_uri(&root.join(media));
    let original = std::fs::read_to_string(root.join(media)).unwrap();
    let changed = original.replace("'url', 'url'", "'url', 'ulr'");
    let previous = check_live_url_field(&server, &client, &key, &target, &changed);
    write_file(root, media, &changed);
    let current = wait_for_index_change(&server, &uris, &previous).expect("index change");
    assert_ne!(previous[&key].input_revision, current[&key].input_revision);
    assert!(current[&key].diagnostics.is_empty());
    client.shutdown().unwrap();
}

#[test]
fn script_writer_inputs_track_live_and_saved_app_entity_fields() {
    use super::twig_app_script_test::{
        repository::SCRIPT,
        writer::{ENTITIES, SCHEMA, custom_fixture},
    };
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    custom_fixture(root);
    let source = "{% do services.writer.upsert('ce_badge', [{badgeLabl: value, enabled: true, preferences: {anything: 1}}]) %}";
    write_file(root, SCRIPT, source);
    let server = super::support::workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let uri = open(&client, root, SCRIPT);
    client.wait_diagnostics(&[uri.as_str()]);
    let key = (uri.clone(), "shopware.app_script.writer".to_owned());
    let uris = [uri.clone()];
    let before = audit(&server, &uris);
    assert_eq!(
        before[&key].diagnostics.len(),
        1,
        "{:?}",
        before[&key].diagnostics
    );
    let xml = file_uri(&root.join(ENTITIES));
    let changed = SCHEMA.replace("badge_label", "badge_labl");
    let retyped = changed.replace("<bool ", "<int ");
    let required = changed.replace("<many-to-one ", r#"<many-to-one required="true" "#);
    let reported = |code: &str| {
        let report = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":uri}}),
        );
        report["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == code)
    };
    client.open(&xml, 1, &changed);
    assert!(!reported("app_script.unknown-writer-field"));
    let live = audit(&server, &uris);
    assert_ne!(before[&key].input_revision, live[&key].input_revision);
    assert!(!reported("app_script.invalid-writer-value"));
    client.change(&xml, 2, &retyped);
    assert!(reported("app_script.invalid-writer-value"));
    client.change(&xml, 3, &required);
    assert!(reported("app_script.missing-required-field"));
    client.close_document(&xml);
    assert!(!reported("app_script.missing-required-field"));
    assert!(reported("app_script.unknown-writer-field"));
    assert!(!reported("app_script.invalid-writer-value"));
    let mut previous = audit(&server, &uris);
    for (file, source, expected) in [
        (ENTITIES, changed.as_str(), 0),
        (ENTITIES, required.as_str(), 1),
        (ENTITIES, changed.as_str(), 0),
        (ENTITIES, retyped.as_str(), 1),
        (ENTITIES, SCHEMA, 1),
        ("custom/apps/Demo/manifest.xml", "<manifest/>", 0),
    ] {
        write_file(root, file, source);
        let current = wait_for_index_change(&server, &uris, &previous).expect("index change");
        assert_ne!(previous[&key].input_revision, current[&key].input_revision);
        assert_eq!(current[&key].diagnostics.len(), expected, "{file}");
        previous = current;
    }
    client.shutdown().unwrap();
}

#[test]
fn script_criteria_follow_hook_dal_and_open_php_changes() {
    use super::twig_app_script_test::repository::{SCRIPT, fixture};
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    let source = "{% set c = {term: '🔎', sort: '-cover.ulr'} %}\n{% do services.store.search('product', c) %}";
    write_file(root, SCRIPT, source);
    let server = super::support::workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let uri = open(&client, root, SCRIPT);
    client.wait_diagnostics(&[uri.as_str()]);
    let uris = [uri.clone()];
    let key = (uri.clone(), "shopware.app_script.criteria".to_owned());
    let before = audit(&server, &uris);
    check_url_fix(&client, &uri, source, &before[&key]);
    let media = "src/MediaDefinition.php";
    let target = file_uri(&root.join(media));
    let original = std::fs::read_to_string(root.join(media)).unwrap();
    let changed = original.replace("'url', 'url'", "'url', 'ulr'");
    let mut previous = check_live_url_field(&server, &client, &key, &target, &changed);

    let factories = "src/Facades.php";
    let changed_hook = std::fs::read_to_string(root.join(factories))
        .unwrap()
        .replace("'store'", "'other'");
    for (file, contents, expected) in [
        (media, changed, 0),
        (media, original, 1),
        (factories, changed_hook, 0),
    ] {
        write_file(root, file, &contents);
        let current = wait_for_index_change(&server, &uris, &previous).expect("index change");
        assert_ne!(previous[&key].input_revision, current[&key].input_revision);
        assert_eq!(current[&key].diagnostics.len(), expected, "{file}");
        previous = current;
    }
    client.shutdown().unwrap();
}

#[test]
fn twig_translated_fields_follow_dal_updates() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let definition = "src/ProductDefinition.php";
    let model = r"<?php class ProductDefinition extends EntityDefinition {
        public function getEntityName(): string {return 'product';}
        public function getEntityClass(): string {return ProductEntity::class;}
        protected function defineFields(): FieldCollection {return new FieldCollection([new TranslatedField('name')]);}
    }";
    write_file(root, definition, model);
    write_file(
        root,
        "src/ProductEntity.php",
        "<?php class ProductEntity { public function getTranslated(): array { return []; } public function getName(): ?string {return null;} } class StoreProduct extends ProductEntity {}",
    );
    let page = "templates/page.html.twig";
    write_file(
        root,
        page,
        r"{# @var item \ProductEntity|\StoreProduct #}
{{ item.translated.name }}
{{ item.translated.namx }}",
    );
    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let uri = open(&client, root, page);
    client.wait_diagnostics(&[uri.as_str()]);
    let key = (uri.clone(), "twig.member.missing".to_owned());
    let uris = [uri.clone()];
    let before = audit(&server, &uris);
    let warnings = &before[&key].diagnostics;
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].range.start.line, 2);
    assert!(warnings[0].message.contains("namx"));
    let request = json!({"textDocument":{"uri":uri},"position":{"line":1,"character":20}});
    let hover = client.call("textDocument/hover", request.clone());
    assert!(
        hover["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("string"),
        "{hover}"
    );
    let location = client.call("textDocument/definition", request);
    assert_eq!(location.as_array().unwrap().len(), 1, "{location}");
    assert_eq!(location[0]["uri"], file_uri(&root.join(definition)));
    write_file(root, definition, &model.replace("'name'", "'namx'"));
    let after = wait_for_index_change(&server, &uris, &before).expect("DAL update");
    assert_ne!(before[&key].input_revision, after[&key].input_revision);
    let warnings = &after[&key].diagnostics;
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].range.start.line, 1);
    client.shutdown().unwrap();
}

#[test]
fn twig_cms_data_follows_service_tags_and_partial_callers_only_suggest() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    write_file(
        root,
        "src/CmsSlotEntity.php",
        r"<?php
        namespace Shopware\Core\Content\Cms\Aggregate\CmsSlot;
        class CmsSlotEntity { public function getData(): ?\App\BaseStruct {} }",
    );
    let model = "src/Resolver.php";
    write_file(
        root,
        model,
        r"<?php
        namespace App;
        use Shopware\Core\Content\Cms\Aggregate\CmsSlot\CmsSlotEntity;
        class Resolver {
            public function getType(): string { return 'promo'; }
            public function enrich(CmsSlotEntity $slot): void {
                $data = new PromoStruct();
                $slot->setData($data);
            }
        }
        class BaseStruct {}
        class PromoStruct extends BaseStruct { public function getProduct(): Product {} }
        class Product { public function getNumber(): string {} }",
    );
    let services = "config/services.yaml";
    write_file(
        root,
        services,
        "services:\n  App\\Resolver:\n    tags: ['shopware.cms.data_resolver']\n",
    );
    let element = "templates/storefront/element/cms-element-promo.html.twig";
    write_file(
        root,
        element,
        "{{ element.data.product }}\n{{ element.data.missing }}\n{% sw_include 'box.html.twig' with {product: element.data.product} %}",
    );
    write_file(
        root,
        "templates/unknown.html.twig",
        "{% include 'box.html.twig' with {product: dynamic} only %}",
    );
    write_file(
        root,
        "templates/box.html.twig",
        "{% include 'card.html.twig' %}",
    );
    let card = "templates/card.html.twig";
    write_file(root, card, "{{ product.number }}\n{{ product.missing }}");
    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let card = open(&client, root, card);
    let element = open(&client, root, element);
    client.wait_diagnostics(&[&card, &element]);
    let uris = [card.clone(), element.clone()];
    let key = |uri: &str| (uri.to_owned(), "twig.member.missing".to_owned());
    let before = audit(&server, &uris);
    let issues = &before[&key(&element)].diagnostics;
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].message.contains("missing"));
    assert!(before[&key(&card)].diagnostics.is_empty());
    let at = |uri: &str, character: u32| json!({"textDocument":{"uri":uri},"position":{"line":0,"character":character}});
    let slots = client.call("textDocument/completion", at(&element, 11));
    let slots = slots.get("items").unwrap_or(&slots).as_array().unwrap();
    let data = slots.iter().find(|item| item["label"] == "data").unwrap();
    assert!(
        data["detail"].as_str().unwrap().contains("PromoStruct"),
        "{data}"
    );
    let data = client.call("textDocument/hover", at(&element, 12));
    let detail = data["contents"]["value"].as_str().unwrap();
    assert!(
        detail.contains("PromoStruct") && detail.contains("Resolver::enrich"),
        "{detail}"
    );
    let hover = client.call("textDocument/hover", at(&card, 12));
    assert!(hover.to_string().contains("getNumber"), "{hover}");
    let location = client.call("textDocument/definition", at(&card, 12));
    assert_eq!(location[0]["uri"], file_uri(&root.join(model)));
    let items = client.call("textDocument/completion", at(&card, 11));
    let items = items.get("items").unwrap_or(&items).as_array().unwrap();
    assert!(items.iter().any(|i| i["label"] == "number"));
    let mut rename = at(&card, 12);
    rename["newName"] = json!("reference");
    let edit = client.request("textDocument/rename", rename);
    assert!(edit["result"].is_null(), "{edit}");

    write_file(root, services, "services:\n  App\\Resolver: ~\n");
    let after = wait_for_index_change(&server, &uris, &before).expect("removed CMS service tag");
    assert_ne!(
        before[&key(&element)].input_revision,
        after[&key(&element)].input_revision
    );
    assert!(after[&key(&element)].diagnostics.is_empty());
    assert!(
        client
            .call("textDocument/definition", at(&card, 12))
            .is_null()
    );
    client.shutdown().unwrap();
}

#[test]
fn twig_include_arguments_follow_live_types_and_php_members() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let model = "<?php class Section { public function getTitle(): string {return 'hi';} }";
    write_file(root, "src/Section.php", model);
    let page = "templates/page.html.twig";
    let source = "{# @var section Section #}\n😀{% include 'card.html.twig' with {title: section.title, count: '2'} only %}";
    write_file(root, page, source);
    let target = file_uri(&write_file(
        root,
        "templates/card.html.twig",
        "{% types { title: 'string', count: 'int' } %}",
    ));
    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(
        root,
        json!({"configuration":{"diagnostics":{"rules":{
            "twig.include.type":"error", "twig.include.missing":"off"
        }}}}),
    );
    client.wait_notification("shopware/indexingCompleted");
    let uri = open(&client, root, page);
    let key = (uri.clone(), "twig.include".to_owned());
    let uris = [uri.clone()];
    // A slow run publishes partial results before the complete set, so a
    // publication can still describe the state before the last edit.
    let wait_warnings = |expected: &dyn Fn(&[Value]) -> bool| loop {
        let publication = client.wait_diagnostics(&[&uri]);
        let warnings: Vec<Value> = publication[&uri]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| {
                d["code"]
                    .as_str()
                    .is_some_and(|c| c.starts_with("twig.include."))
            })
            .cloned()
            .collect();
        if expected(&warnings) {
            break warnings;
        }
    };
    let only_at = |start: Value| {
        move |warnings: &[Value]| warnings.len() == 1 && warnings[0]["range"]["start"] == start
    };
    let initial = wait_warnings(&|warnings| !warnings.is_empty());
    assert_eq!(initial.len(), 1, "{initial:?}");
    assert_eq!(initial[0]["code"], "twig.include.type");
    assert_eq!(initial[0]["severity"], 1);
    let position = |needle| json!({"line":1, "character":source.lines().nth(1).unwrap().split(needle).next().unwrap().encode_utf16().count()});
    assert_eq!(initial[0]["range"]["start"], position("'2'"));
    let before = audit(&server, &uris);
    client.open(
        &target,
        1,
        "\n🎨{% types { title: 'string', count: 'string', extra: 'int' } %}",
    );
    wait_warnings(&|warnings| warnings.is_empty());
    let edited = audit(&server, &uris);
    assert_ne!(before[&key].input_revision, edited[&key].input_revision);
    let locations = client.call(
        "textDocument/definition",
        json!({"textDocument":{"uri":uri},"position":position("itle:")}),
    );
    assert_eq!(locations[0]["uri"], target, "{locations}");
    assert_eq!(
        locations[0]["range"]["start"],
        json!({"line":1,"character":13})
    );
    client.change(&target, 2, "{% types { title: 'int', count: 'string' } %}");
    wait_warnings(&only_at(position("section.title")));
    client.close_document(&target);
    let restored = wait_warnings(&only_at(position("'2'")));
    assert_eq!(restored[0]["range"], initial[0]["range"]);
    let saved = audit(&server, &uris);
    write_file(
        root,
        "src/Section.php",
        &model.replace("string", "int").replace("'hi'", "42"),
    );
    let after = wait_for_index_change(&server, &uris, &saved).expect("PHP getter update");
    assert_ne!(saved[&key].input_revision, after[&key].input_revision);
    assert_eq!(after[&key].diagnostics.len(), 2);
    client.shutdown().unwrap();
}

#[test]
fn dal_field_paths_follow_saved_and_unsaved_php_definitions() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    super::twig_app_script_test::repository::fixture(root);
    let js = "Resources/app/administration/src/view.ts";
    let source = "const c = new Criteria(); /* 🔎 */ c.addFilter(Criteria.equals('cover.ulr', true)); this.repositoryFactory.create('product').search(c);";
    write_file(root, js, source);
    let server = super::support::workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(
        root,
        json!({"configuration":{"domains":{"shopware.appScripts":false}}}),
    );
    client.wait_notification("shopware/indexingCompleted");
    let uri = open(&client, root, js);
    client.wait_diagnostics(&[uri.as_str()]);
    let uris = [uri.clone()];
    let key = (uri.clone(), "shopware.dal.field".to_owned());
    let before = audit(&server, &uris);
    check_url_fix(&client, &uri, source, &before[&key]);
    let media = "src/MediaDefinition.php";
    let target = file_uri(&root.join(media));
    let original = std::fs::read_to_string(root.join(media)).unwrap();
    let changed = original.replace("'url', 'url'", "'url', 'ulr'");
    let restored = check_live_url_field(&server, &client, &key, &target, &changed);
    write_file(root, media, &changed);
    let saved = wait_for_index_change(&server, &uris, &restored).expect("index change");
    assert_ne!(saved[&key].input_revision, restored[&key].input_revision);
    assert!(saved[&key].diagnostics.is_empty());
    client.shutdown().unwrap();
}

#[test]
fn dal_field_paths_respect_rule_and_domain_in_php() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    super::twig_app_script_test::repository::fixture(root);
    let definition = "src/MediaDefinition.php";
    let source = std::fs::read_to_string(root.join(definition))
        .unwrap()
        .replace(
            "new StringField('url', 'url')",
            "(new StringField('url','url'))->addFlags(new Choice(['one','two'], true))",
        );
    write_file(root, definition, &source);
    let uri = file_uri(&root.join("src/Filter.php"));
    let script = file_uri(&root.join(super::twig_app_script_test::repository::SCRIPT));
    let unknown = "shopware.dal.unknown-field";
    let choice = "shopware.dal.invalid-filter-choice";
    let twig_choice = "app_script.invalid-filter-choice";
    for (configuration, severity, twig_severity) in [
        (
            json!({"diagnostics":{"rules":{(unknown):"error",(choice):"error",(twig_choice):"error"}}}),
            Some(1),
            Some(1),
        ),
        (
            json!({"diagnostics":{"rules":{(unknown):"off",(choice):"off",(twig_choice):"off"}}}),
            None,
            None,
        ),
        (json!({"domains":{"shopware.dal":false}}), None, None),
        (
            json!({"domains":{"shopware.appScripts":false}}),
            Some(2),
            None,
        ),
    ] {
        let server = super::support::workspace_server(root, cache.path());
        let client = TestClient::start(&server);
        client.initialize(root, json!({"configuration":configuration}));
        client.wait_notification("shopware/indexingCompleted");
        client.open(&uri, 1, "<?php new EqualsFilter('product.cover.ulr', 1); new EqualsFilter('product.cover.url','other');");
        client.open(
            &script,
            1,
            "{% do services.repository.search('media',{filter:{url:'other'}}) %}",
        );
        let verify = |uri: &str, code: &str, severity: Option<u64>| {
            let result = client.call(
                "textDocument/diagnostic",
                json!({"textDocument":{"uri":uri}}),
            );
            let diagnostic = result["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|d| d["code"] == code);
            assert_eq!(
                diagnostic.map(|d| d["severity"].as_u64().unwrap()),
                severity,
                "{configuration} {code} {result}"
            );
        };
        verify(&uri, unknown, severity);
        verify(&uri, choice, severity);
        verify(&script, twig_choice, twig_severity);
        client.shutdown().unwrap();
    }
}

mod php_repository;

#[test]
fn twig_component_props_follow_live_php_and_twig_inputs() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let class = r"<?php namespace App\Twig\Components;
#[\Symfony\UX\TwigComponent\Attribute\AsTwigComponent]
class Badge { public int $count = 0; }";
    let php = file_uri(&write_file(root, "src/Twig/Components/Badge.php", class));
    let target = "templates/components/Card.html.twig";
    let template = file_uri(&write_file(root, target, "{% props label %}"));
    let page = "templates/page.html.twig";
    let source = "😀<twig:Badge count=\"2\" />\n{{ component('Card', {lable: text}) }}";
    write_file(root, page, source);
    let server = Server::new(None, "", "test");
    server.configure_project_detection(true, false);
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(
        root,
        json!({"configuration":{"diagnostics":{"rules":{
            "twig.component.prop.type":"error", "twig.component.prop.typo":"off"
        }}}}),
    );
    client.wait_notification("shopware/indexingCompleted");
    let uri = open(&client, root, page);
    let key = (uri.clone(), "twig.component.prop".to_owned());
    let uris = [uri.clone()];
    let warnings = || {
        let publication = client.wait_diagnostics(&[&uri]);
        publication[&uri]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| {
                d["code"]
                    .as_str()
                    .is_some_and(|c| c.starts_with("twig.component.prop."))
            })
            .cloned()
            .collect::<Vec<_>>()
    };
    let initial = warnings();
    assert_eq!(initial.len(), 1, "{initial:?}");
    assert_eq!(initial[0]["code"], "twig.component.prop.type");
    assert_eq!(initial[0]["severity"], 1);
    assert_eq!(
        initial[0]["range"]["start"],
        json!({"line":0, "character":"😀<twig:Badge count=".encode_utf16().count()})
    );
    let before = audit(&server, &uris);
    client.open(&php, 1, &class.replace("int $count = 0", "string $count"));
    assert!(warnings().is_empty());
    let php_edit = audit(&server, &uris);
    assert_ne!(before[&key].input_revision, php_edit[&key].input_revision);
    client.open(&template, 1, "{% props text %}");
    let changed = warnings();
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert_eq!(changed[0]["code"], "twig.component.prop.missing");
    let twig_edit = audit(&server, &uris);
    assert_ne!(
        php_edit[&key].input_revision,
        twig_edit[&key].input_revision
    );
    client.change(&template, 2, "{% props text = '' %}");
    assert!(warnings().is_empty());
    client.close_document(&template);
    assert!(warnings().is_empty());
    client.close_document(&php);
    assert_eq!(warnings()[0]["range"], initial[0]["range"]);
    let saved = audit(&server, &uris);
    write_file(root, target, "{% props text %}");
    let after = wait_for_index_change(&server, &uris, &saved).expect("Twig prop update");
    assert_ne!(saved[&key].input_revision, after[&key].input_revision);
    assert_eq!(after[&key].diagnostics.len(), 2);
    client.shutdown().unwrap();
}

#[test]
fn app_script_inputs_follow_config_manifest_and_dal_changes() {
    use super::twig_app_script_test::repository::{SCRIPT, fixture};
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    let script = SCRIPT.replace("/sample/", "/example/");
    let config = "custom/apps/Demo/Resources/config/config.xml";
    let manifest = "custom/apps/Demo/manifest.xml";
    let entities = "custom/apps/Demo/Resources/entities.xml";
    let owned = r#"<entities><entity name="ce_example"/></entities>"#;
    write_file(root, entities, owned);
    let schema = r#"<config schema="SystemConfig/Schema/config.xsd"><card><input-field type="bool"><name>active</name></input-field></card></config>"#;
    let permissions = "<manifest><meta><name>Demo</name></meta><permissions><read>product</read></permissions></manifest>";
    let changed = schema.replace("active", "enabled");
    let allowed = permissions.replace("</permissions>", "<update>media</update></permissions>");
    write_file(root, config, schema);
    write_file(root, manifest, permissions);
    write_file(
        root,
        &script,
        "{{ services.config.app('enabled') }}\n{% do services.repository.search('product', {associations:{cover:{}}}) %}\n{% do services.store.search('photo', {}) %}\n{% do services.repository.search('ce_example', {}) %}",
    );
    let server = super::support::workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let uri = open(&client, root, &script);
    client.wait_diagnostics(&[uri.as_str()]);
    let key = (uri.clone(), "shopware.app_script".to_owned());
    let uris = [uri.clone()];
    let mut before = audit(&server, &uris);
    assert!(before[&key].input_revision.is_some());
    assert_eq!(
        before[&key].diagnostics.len(),
        3,
        "{:?}",
        before[&key].diagnostics
    );
    let reported = |code: &str| {
        let report = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":uri}}),
        );
        report["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["code"] == code)
    };
    for (path, source, code) in [
        (config, &changed, "app_script.unknown-config-key"),
        (manifest, &allowed, "app_script.permission-missing"),
    ] {
        let target = file_uri(&root.join(path));
        assert!(reported(code));
        client.open(&target, 1, source);
        assert!(!reported(code), "{code} still reported with live XML");
        client.close_document(&target);
        assert!(reported(code), "{code} must return after close");
    }
    let entities_uri = file_uri(&root.join(entities));
    client.open(&entities_uri, 1, "<entities/>");
    assert!(reported("app_script.unknown-config-key"));
    let live = audit(&server, &uris);
    assert_eq!(live[&key].diagnostics.len(), 4);
    client.close_document(&entities_uri);
    assert!(reported("app_script.unknown-config-key"));
    before = audit(&server, &uris);
    assert_eq!(before[&key].diagnostics.len(), 3);
    let photo = r"<?php namespace App;
        class PhotoDefinition extends EntityDefinition {
            protected function defineFields(): FieldCollection {return new FieldCollection([new StringField('url', 'url')]);}
            public function getEntityName(): string {return 'photo';}
        }";
    for (file, source, count) in [
        (config, changed, 2),
        (manifest, allowed, 1),
        ("src/PhotoDefinition.php", photo.to_owned(), 0),
        (entities, "<entities/>".to_owned(), 1),
        (entities, owned.to_owned(), 0),
        (config, schema.to_owned(), 1),
    ] {
        write_file(root, file, &source);
        let after = wait_for_index_change(&server, &uris, &before).expect("index change");
        assert_ne!(
            after[&key].input_revision, before[&key].input_revision,
            "{file}"
        );
        assert_eq!(
            after[&key].diagnostics.len(),
            count,
            "{file} {:?}",
            after[&key].diagnostics
        );
        before = after;
    }
    std::fs::remove_file(root.join(config)).unwrap();
    let after = wait_for_index_change(&server, &uris, &before).expect("config removed");
    assert!(after[&key].diagnostics.is_empty());
    client.shutdown().unwrap();
}

#[test]
fn script_writer_choices_invalidate_on_php_backing_changes_and_recheck_lazy_fixes() {
    let script = "🔎 {% do services.writer.upsert('product', [{cover: {origin: 'ai_generatd', status: 'onn'}}]) %}";
    check_live_choices(
        super::twig_app_script_test::repository::SCRIPT,
        script,
        "shopware.app_script.writer",
        "app_script.invalid-writer-choice",
    );
}

#[test]
fn repository_filter_choices_track_live_and_saved_php_in_all_languages() {
    check_live_choices(
        super::twig_app_script_test::repository::SCRIPT,
        "🔎 {% do services.repository.search('product',{filter:[{type:'equals',field:'cover.origin',value:'ai_generatd'}, {type:'equals',field:'cover.status',value:'onn'}]}) %}",
        "shopware.app_script.criteria",
        "app_script.invalid-filter-choice",
    );
    check_live_choices(
        "src/Example.php",
        "<?php /* 🔎 */ new EqualsFilter('product.cover.origin','ai_generatd'); new EqualsAnyFilter('product.cover.status',['onn']);",
        "shopware.dal.field",
        "shopware.dal.invalid-filter-choice",
    );
    check_live_choices(
        "Resources/app/administration/src/view.ts",
        "const c=new Criteria(); /* 🔎 */ c.addFilter(Criteria.equals('cover.origin','ai_generatd')); c.addFilter(Criteria.equalsAny('cover.status',['onn'])); this.repositoryFactory.create('product').search(c);",
        "shopware.dal.field",
        "shopware.dal.invalid-filter-choice",
    );
}

fn check_live_choices(path: &str, script: &str, inspection: &str, code: &str) {
    use super::twig_app_script_test::repository::fixture;
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    fixture(root);
    let definition = "src/MediaDefinition.php";
    let source = std::fs::read_to_string(root.join(definition))
        .unwrap()
        .replace(
            "new StringField",
            r"
        new EnumField('origin','origin', Origin::Generated),
        (new StringField('status','status'))->addFlags(new Choice([Kinds::ACTIVE], strict:true)),
        new StringField",
        );
    write_file(root, definition, &source);
    let backing = "src/Origin.php";
    let initial = r"<?php namespace App;
enum Origin: string {case Generated='ai_generated'; case Modified='ai_modified';}
class Kinds { const ACTIVE = 'on'; }";
    let modified = initial
        .replace("ai_generated", "ai_generatd")
        .replace("'on'", "'onn'");
    write_file(root, backing, initial);
    write_file(root, path, script);
    let server = super::support::workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    let init=client.call("initialize",json!({
        "rootUri":file_uri(root),
        "capabilities":{
            "workspace":{"workspaceEdit":{"documentChanges":true}},
            "textDocument":{"codeAction":{"dataSupport":true,"disabledSupport":true,"resolveSupport":{"properties":["edit"]}}}
        }
    }));
    assert!(
        init["capabilities"]["completionProvider"]["triggerCharacters"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c == "[")
    );
    client.notify("initialized", json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let uri = open(&client, root, path);
    client.wait_diagnostics(&[&uri]);
    let uris = [uri.clone()];
    let key = (uri.clone(), inspection.to_owned());
    let check = |expected| {
        let report = client.call(
            "textDocument/diagnostic",
            json!({"textDocument":{"uri":uri}}),
        );
        let count = report["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["code"] == code)
            .count();
        assert_eq!(count, expected, "{report}");
        let state = audit(&server, &uris);
        assert_eq!(state[&key].diagnostics.len(), expected);
        assert!(state[&key].input_revision.is_some());
        state
    };
    let before = check(2);
    let problem = &before[&key].diagnostics[0];
    let start = script
        .split_once("'ai_generatd'")
        .unwrap()
        .0
        .encode_utf16()
        .count() as u32;
    assert_eq!(problem.range.start.character, start);
    let completion = |name: &str| {
        let result = client.call(
            "textDocument/completion",
            json!({
                "textDocument":{"uri":uri}, "position":{"line":0,"character":start+3}
            }),
        );
        result
            .get("items")
            .unwrap_or(&result)
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["label"] == name)
            .map(|item| item["textEdit"].clone())
    };
    let edit = completion("ai_generated").unwrap_or_else(|| panic!("missing enum value in {path}"));
    assert_eq!(edit["newText"], "ai_generated");
    assert_eq!(
        edit["range"],
        json!({
            "start":{"line":0,"character":start+1},
            "end":{"line":0,"character":start+1+"ai_generatd".len() as u32}
        })
    );
    let actions = client.call(
        "textDocument/codeAction",
        json!({
            "textDocument":{"uri":uri}, "range":problem.range,
            "context":{"diagnostics":[problem],"only":["quickfix"]}
        }),
    );
    let action = actions
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["title"] == "Use 'ai_generated'")
        .unwrap_or_else(|| panic!("{actions}"));
    let resolved = client.call("codeAction/resolve", action.clone());
    let edit = &resolved["edit"]["documentChanges"][0]["edits"][0];
    assert_eq!(edit["newText"], "'ai_generated'", "{resolved}");
    assert_eq!(edit["range"], json!(problem.range));
    let target = file_uri(&root.join(backing));
    client.open(&target, 1, &modified);
    let changed = check(0);
    assert!(completion("ai_generated").is_none());
    assert!(completion("ai_generatd").is_some());
    assert_ne!(before[&key].input_revision, changed[&key].input_revision);
    let stale = client.request("codeAction/resolve", action.clone());
    assert!(stale["result"]["edit"].is_null(), "{stale}");
    client.change(&target, 2, initial);
    check(2);
    client.change(&target, 3, "<?php namespace App;");
    check(0);
    assert!(completion("ai_generated").is_none());
    client.close_document(&target);
    let restored = check(2);
    assert!(completion("ai_generated").is_some());
    write_file(root, backing, &modified);
    let after =
        wait_for_index_change(&server, &uris, &restored).expect("updated backing declarations");
    assert_ne!(restored[&key].input_revision, after[&key].input_revision);
    check(0);
    client.shutdown().unwrap();
}
