//! Editor requests through the production LSP session, on a plugin next to a
//! small platform. `Typing` cases edit the document before every request, the
//! way an editor asks again after each keystroke. `Cursor` cases ask about an
//! unchanged document. `Save` cases write a file and wait until the indexes
//! have it, which also drops everything the providers remember per index
//! revision.
//!
//! Every case checks its answer once before it is measured, so a fixture that
//! stops resolving fails instead of measuring an empty response.

use std::path::Path;
use std::sync::{Arc, Mutex};

use criterion::{Criterion, criterion_group, criterion_main};
use serde_json::{Value, json};
use swlsp_bench::write_file;
use swlsp_cli::{Cancel, CliSession, SessionOptions};
use swlsp_indexer::{CancelToken, FileScanner};

/// Services of the platform. Listeners, decorators and tagged services of the
/// plugin are a tenth of it each.
const SERVICES: usize = 300;
const PLUGIN: &str = "custom/plugins/AcmeShop";
const SUBSCRIBER: &str = "custom/plugins/AcmeShop/src/Subscriber/ProductSubscriber.php";
const TEMPLATE: &str =
    "custom/plugins/AcmeShop/src/Resources/views/storefront/page/product.html.twig";
const SAVED: &str = "custom/plugins/AcmeShop/src/Step/Step0.php";

fn platform(root: &Path) {
    write_file(
        root,
        "composer.json",
        r#"{"name":"acme/shop","require":{"shopware/core":"6.7.0.0"},"autoload":{"psr-4":{"Shopware\\Core\\":"core/"}}}"#,
    );
    write_file(
        root,
        "core/Symfony.php",
        "<?php
namespace Symfony\\Component\\EventDispatcher { interface EventSubscriberInterface { public static function getSubscribedEvents(): array; } }
namespace Symfony\\Component\\DependencyInjection\\Attribute {
    #[\\Attribute] class AsDecorator { public function __construct(string $decorates, int $priority = 0) {} }
}
",
    );
    write_file(
        root,
        "core/Product/ProductGateway.php",
        "<?php
namespace Shopware\\Core\\Product;

interface ProductGateway
{
    /** Loads one product by its identifier. */
    public function load(string $id): Product;
    public function search(string $term, int $limit = 25): array;
    public function delete(string $id): void;
}
",
    );
    write_file(
        root,
        "core/Product/Product.php",
        "<?php
namespace Shopware\\Core\\Product;

class Product
{
    public function getId(): string { return ''; }
    public function getName(): ?string { return null; }
    public function getStock(): int { return 0; }
}
",
    );
    write_file(
        root,
        "core/Step.php",
        "<?php\nnamespace Shopware\\Core;\ninterface Step { public function run(): void; }\n",
    );
    let mut services = String::from(
        "<container><services>\n<service id=\"Shopware\\Core\\Runner\"><argument type=\"tagged_iterator\" tag=\"shop.step\"/></service>\n",
    );
    for index in 0..SERVICES {
        services.push_str(&format!(
            "<service id=\"Shopware\\Core\\Service\\Service{index}\"><argument type=\"service\" id=\"Shopware\\Core\\Service\\Service{}\"/></service>\n",
            (index + 1) % SERVICES
        ));
        write_file(
            root,
            &format!("core/Service/Service{index}.php"),
            &format!(
                "<?php
namespace Shopware\\Core\\Service;

use Shopware\\Core\\Product\\ProductGateway;

class Service{index}
{{
    public function __construct(private readonly ProductGateway $products) {{}}

    public function run(string $id): string
    {{
        $product = $this->products->load($id);
        return $product->getName() ?? $product->getId();
    }}
}}
"
            ),
        );
        write_file(
            root,
            &format!("core/Event/Event{index}.php"),
            &format!(
                "<?php\nnamespace Shopware\\Core\\Event;\nclass Event{index} {{ public function getProductId(): string {{ return ''; }} }}\n"
            ),
        );
    }
    services.push_str("</services></container>\n");
    write_file(root, "core/Resources/config/services.xml", &services);
}

fn plugin(root: &Path) {
    let write = |relative: &str, content: &str| {
        write_file(root, &format!("{PLUGIN}/{relative}"), content);
    };
    write(
        "composer.json",
        r#"{"name":"acme/shop-plugin","type":"shopware-platform-plugin","require":{"shopware/core":"6.7.0.0"},"autoload":{"psr-4":{"Acme\\":"src/"}},"extra":{"shopware-plugin-class":"Acme\\AcmeShop"}}"#,
    );
    write(
        "src/AcmeShop.php",
        "<?php\nnamespace Acme;\nclass AcmeShop {}\n",
    );
    let mut services = String::from(
        "<container><services>\n<service id=\"Acme\\Subscriber\\ProductSubscriber\"><tag name=\"kernel.event_subscriber\"/></service>\n",
    );
    let mut routes = String::new();
    let mut snippets = String::from("{\"acme\": {");
    for index in 0..SERVICES / 10 {
        services.push_str(&format!(
            "<service id=\"Acme\\Step\\Step{index}\"><tag name=\"shop.step\" priority=\"{index}\"/></service>
<service id=\"Acme\\Decorator\\Decorator{index}\" decorates=\"Shopware\\Core\\Service\\Service{index}\"/>
<service id=\"Acme\\Subscriber\\Subscriber{index}\"><tag name=\"kernel.event_subscriber\"/></service>\n"
        ));
        write(&format!("src/Step/Step{index}.php"), &step(index, 0));
        write(
            &format!("src/Decorator/Decorator{index}.php"),
            &format!(
                "<?php\nnamespace Acme\\Decorator;\nclass Decorator{index} extends \\Shopware\\Core\\Service\\Service{index} {{}}\n"
            ),
        );
        write(
            &format!("src/Subscriber/Subscriber{index}.php"),
            &format!(
                "<?php
namespace Acme\\Subscriber;

use Shopware\\Core\\Event\\Event{index};
use Symfony\\Component\\EventDispatcher\\EventSubscriberInterface;

class Subscriber{index} implements EventSubscriberInterface
{{
    public static function getSubscribedEvents(): array {{ return [Event{index}::class => ['handle', {index}]]; }}
    public function handle(Event{index} $event): void {{}}
}}
"
            ),
        );
        routes.push_str(&format!(
            "    #[\\Symfony\\Component\\Routing\\Attribute\\Route('/acme/{index}', name: 'frontend.acme.page_{index}')]\n    public function page{index}(): void {{}}\n"
        ));
        snippets.push_str(&format!("\"text_{index}\": \"Text {index}\","));
    }
    services.push_str("</services></container>\n");
    snippets.push_str("\"last\": \"Text\"}}\n");
    write("src/Resources/config/services.xml", &services);
    write("src/Resources/snippet/en_GB/acme.en-GB.json", &snippets);
    write(
        "src/Controller/PageController.php",
        &format!("<?php\nnamespace Acme\\Controller;\nclass PageController\n{{\n{routes}}}\n"),
    );
}

fn step(index: usize, revision: u64) -> String {
    format!(
        "<?php\nnamespace Acme\\Step;\nclass Step{index} implements \\Shopware\\Core\\Step\n{{\n    public function run(): void {{ $revision = {revision}; }}\n}}\n"
    )
}

/// The PHP document: 30 listeners of about ten lines each.
fn subscriber() -> String {
    let mut events = String::new();
    let mut methods = String::new();
    for index in 0..30 {
        events.push_str(&format!(
            "            Event{index}::class => ['onEvent{index}', {index}],\n"
        ));
        methods.push_str(&format!(
            "
    public function onEvent{index}(Event{index} $event): void
    {{
        $product = $this->products->load($event->getProductId());
        if ($product->getStock() > {index}) {{
            $this->names[] = $product->getName() ?? 'unknown';
        }}
        foreach ($this->products->search('term {index}') as $key => $found) {{
            $this->names[$key] = (string) $found;
        }}
    }}
"
        ));
    }
    let imports: String = (0..30)
        .map(|index| format!("use Shopware\\Core\\Event\\Event{index};\n"))
        .collect();
    format!(
        "<?php
namespace Acme\\Subscriber;

{imports}use Shopware\\Core\\Product\\ProductGateway;
use Symfony\\Component\\EventDispatcher\\EventSubscriberInterface;

class ProductSubscriber implements EventSubscriberInterface
{{
    private array $names = [];

    public function __construct(private readonly ProductGateway $products) {{}}

    public static function getSubscribedEvents(): array
    {{
        return [
{events}        ];
    }}
{methods}}}
"
    )
}

fn template() -> String {
    let mut body =
        String::from("{% sw_extends '@Storefront/storefront/page/product.html.twig' %}\n");
    for index in 0..30 {
        body.push_str(&format!(
            "{{% block acme_block_{index} %}}\n    <a class=\"btn\" href=\"{{{{ path('frontend.acme.page_{index}') }}}}\">{{{{ 'acme.text_{index}'|trans }}}}</a>\n{{% endblock %}}\n"
        ));
    }
    body
}

/// An open document in two versions, so that every edit changes the text.
struct Document {
    uri: String,
    texts: [String; 2],
    version: i32,
}

impl Document {
    fn open(session: &CliSession, root: &Path, relative: &str, comment: [&str; 2]) -> Self {
        let opened = session
            .open_document(&root.join(relative).to_string_lossy())
            .unwrap();
        Self {
            uri: opened.uri,
            texts: comment.map(|comment| format!("{}{comment}\n", opened.source)),
            version: opened.version,
        }
    }

    fn edit(&mut self, session: &CliSession) {
        self.version += 1;
        let text = &self.texts[self.version as usize % 2];
        session
            .notify(
                "textDocument/didChange",
                json!({
                    "textDocument": {"uri": self.uri, "version": self.version},
                    "contentChanges": [{"text": text}],
                }),
            )
            .unwrap();
    }

    /// The parameters of a request at the end of the first `before`.
    fn at(&self, before: &str) -> Value {
        let text = &self.texts[0];
        let offset = text.find(before).expect("position in document") + before.len();
        let line = text[..offset].matches('\n').count();
        let character = offset - text[..offset].rfind('\n').map_or(0, |start| start + 1);
        json!({
            "textDocument": {"uri": self.uri},
            "position": {"line": line, "character": character},
        })
    }

    fn whole(&self) -> Value {
        json!({"textDocument": {"uri": self.uri}})
    }
}

fn request(session: &CliSession, method: &str, params: &Value, expected: &str) {
    let answer = session.call_raw(method, params.clone()).unwrap();
    assert!(
        answer.contains(expected),
        "{method} should answer with {expected:?}: {answer:.500}"
    );
}

/// Opens the production session and hands out the scanner of its workspace.
fn session(root: &Path, cache: &Path) -> (CliSession, Arc<FileScanner>) {
    let slot: Arc<Mutex<Option<Arc<FileScanner>>>> = Arc::default();
    let production = swlsp_app::workspace_factory_in(cache.to_owned());
    let captured = slot.clone();
    let factory: swlsp_lsp::WorkspaceFactory = Arc::new(move |ctx, root, server| {
        let workspace = production(ctx, root, server)?;
        *captured.lock().unwrap() = workspace.scanner();
        Ok(workspace)
    });
    let session = CliSession::with_server_factory(
        &Cancel::new(),
        SessionOptions {
            root: root.to_string_lossy().into_owned(),
            version: "bench".to_owned(),
            err_out: None,
            start_index: true,
            allow_unsupported_project: false,
            watch_files: false,
            editor_configuration: None,
        },
        Arc::new(move |version, allow_unsupported_project| {
            let server = swlsp_app::build_server(
                version,
                swlsp_app::Options {
                    allow_unsupported_project,
                },
            );
            server.set_workspace_factory(factory.clone());
            server
        }),
    )
    .unwrap();
    session.wait_for_index().unwrap();
    let scanner = slot.lock().unwrap().take().expect("workspace scanner");
    (session, scanner)
}

fn requests(c: &mut Criterion) {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    platform(&root);
    plugin(&root);
    write_file(&root, SUBSCRIBER, &subscriber());
    write_file(&root, TEMPLATE, &template());
    let (session, scanner) = session(&root, cache.path());
    let mut php = Document::open(&session, &root, SUBSCRIBER, ["// a", "// b"]);
    let mut twig = Document::open(&session, &root, TEMPLATE, ["{# a #}", "{# b #}"]);

    let mut group = c.benchmark_group("Typing");
    for (name, method, params, expected) in [
        (
            "PhpMemberCompletion",
            "textDocument/completion",
            php.at("$product = $this->products->"),
            "\"search\"",
        ),
        (
            "PhpSemanticTokens",
            "textDocument/semanticTokens/full",
            php.whole(),
            "\"data\":[",
        ),
        (
            "PhpCodeLens",
            "textDocument/codeLens",
            php.whole(),
            "shopware.showRunOrder",
        ),
    ] {
        group.bench_function(name, |b| {
            php.edit(&session);
            request(&session, method, &params, expected);
            b.iter(|| {
                php.edit(&session);
                session.call_raw(method, params.clone()).unwrap()
            })
        });
    }
    let route = twig.at("path('frontend.acme.");
    group.bench_function("TwigRouteCompletion", |b| {
        let method = "textDocument/completion";
        twig.edit(&session);
        request(&session, method, &route, "frontend.acme.page_7");
        b.iter(|| {
            twig.edit(&session);
            session.call_raw(method, route.clone()).unwrap()
        })
    });
    group.finish();

    let mut group = c.benchmark_group("Cursor");
    let member = php.at("$product = $this->products->lo");
    let mut references = member.clone();
    references["context"] = json!({"includeDeclaration": true});
    let actions = json!({
        "textDocument": {"uri": php.uri},
        "range": {"start": member["position"], "end": member["position"]},
        "context": {"diagnostics": []},
    });
    for (name, method, params, expected) in [
        (
            "PhpHover",
            "textDocument/hover",
            member.clone(),
            "Loads one product",
        ),
        (
            "PhpDefinition",
            "textDocument/definition",
            member,
            "ProductGateway.php",
        ),
        (
            "PhpReferences",
            "textDocument/references",
            references,
            "Service299.php",
        ),
        (
            "PhpCodeActions",
            "textDocument/codeAction",
            actions,
            "\"title\"",
        ),
    ] {
        group.bench_function(name, |b| {
            request(&session, method, &params, expected);
            b.iter(|| session.call_raw(method, params.clone()).unwrap())
        });
    }
    group.finish();

    let path = root.join(SAVED).to_string_lossy().into_owned();
    let mut revision = 0;
    let mut save = || {
        revision += 1;
        // The scanner skips a file whose content did not change.
        let content = step(0, revision);
        std::fs::write(&path, &content).unwrap();
        scanner
            .index_files(&CancelToken::new(), &[path.as_str()])
            .unwrap();
        content
    };
    let saved = save();
    assert!(scanner.indexed_content_matches(&path, saved.as_bytes()));
    let mut group = c.benchmark_group("Save");
    group.sample_size(20);
    group.bench_function("PhpFileReindex", |b| b.iter(&mut save));
    group.bench_function("PhpFileReindexThenCodeLens", |b| {
        let lenses = php.whole();
        save();
        request(
            &session,
            "textDocument/codeLens",
            &lenses,
            "shopware.showRunOrder",
        );
        b.iter(|| {
            save();
            session
                .call_raw("textDocument/codeLens", lenses.clone())
                .unwrap()
        })
    });
    group.finish();
    session.close().unwrap();
}

criterion_group!(benches, requests);
criterion_main!(benches);
