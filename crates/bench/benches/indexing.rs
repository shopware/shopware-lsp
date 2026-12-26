//! Indexing, semantic packing/restoration, and Administration preparation
//! benchmarks covering the production cold-index and warm-startup hot paths.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use criterion::{BatchSize, Criterion, SamplingMode, criterion_group, criterion_main};
use swlsp_admin::AdminComponentIndexer;
use swlsp_app::Workspace;
use swlsp_bench::PHP_DOCUMENT;
use swlsp_indexer::{CancelToken, ParsedFile, PreparingIndexer, Store as IndexStore};
use swlsp_lsp::{Context, Server};
use swlsp_php_binder::Binder;
use swlsp_php_semantic::{
    Document, LoadError, Store as SemanticStore, WorkspaceGraph, WorkspaceGraphDecoder,
    WorkspaceGraphLoader, WorkspaceRestoreCapacity,
};
use tempfile::TempDir;

struct MemoryGraphLoader {
    encoded: HashMap<String, Vec<u8>>,
}

impl WorkspaceGraphLoader for MemoryGraphLoader {
    fn load_workspace_graph(&self, path: &str) -> Result<Arc<WorkspaceGraph>, LoadError> {
        let bytes = self
            .encoded
            .get(path)
            .ok_or_else(|| LoadError::new(format!("missing graph for {path}")))?;
        let graph = WorkspaceGraphDecoder::new()
            .decode(bytes)
            .map_err(|error| LoadError::new(error.to_string()))?;
        Ok(Arc::new(graph))
    }

    fn visit_encoded_graphs(
        &self,
        paths: &[&str],
        visit: &mut dyn FnMut(&str, &[u8]),
    ) -> Result<bool, LoadError> {
        for &path in paths {
            if let Some(bytes) = self.encoded.get(path) {
                visit(path, bytes);
            }
        }
        Ok(true)
    }
}

struct WorkspaceGuard {
    workspace: Workspace,
    _cache: Option<TempDir>,
}

impl Drop for WorkspaceGuard {
    fn drop(&mut self) {
        self.workspace.close_workspace().expect("close workspace");
    }
}

fn write_file(root: &Path, relative: &str, content: &str) {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn bind_php(path: &str, source: &str) -> Document {
    let parse = swlsp_parser_php::parse(source);
    Binder::new().bind(path, 1, &parse.tree)
}

fn php_semantic_documents() -> Vec<Document> {
    let mut documents = Vec::with_capacity(42);
    documents.push(bind_php("/bench/src/Core/Document01.php", PHP_DOCUMENT));
    documents.push(bind_php(
        "/bench/src/Contract/HandlerInterface.php",
        r#"<?php
namespace Acme\Contract;

interface HandlerInterface
{
    /** @param array<string, mixed> $context */
    public function handle(string $id, array $context = []): string;
}

trait LoggingTrait
{
    protected function logAction(string $action): void {}
}

abstract class BaseHandler implements HandlerInterface
{
    use LoggingTrait;

    public function __construct(protected readonly string $prefix) {}

    public function prefix(): string
    {
        return $this->prefix;
    }
}
"#,
    ));

    for index in 0..40 {
        let next = (index + 1) % 40;
        let source = format!(
            r#"<?php
namespace Acme\Handler;

use Acme\Contract\BaseHandler;

#[\Attribute]
class Handler{index} extends BaseHandler
{{
    public const CODE = 'acme.handler.{index}';

    public function __construct(
        private readonly Handler{next} $next,
        string $prefix = 'acme',
    ) {{
        parent::__construct($prefix);
    }}

    /**
     * @param array<string, mixed> $context
     * @return non-empty-string
     */
    public function handle(string $id, array $context = []): string
    {{
        $this->logAction($id);
        return $this->prefix() . ':' . $this->next->format($id, $context);
    }}

    /** @param array<string, mixed> $context */
    public function format(string $id, array $context = []): string
    {{
        return self::CODE . ':' . $id . ':' . count($context);
    }}
}}
"#
        );
        documents.push(bind_php(
            &format!("/bench/src/Handler/Handler{index}.php"),
            &source,
        ));
    }
    documents
}

fn admin_js_source() -> String {
    let mut computed = String::new();
    let mut methods = String::new();
    for index in 0..24 {
        computed.push_str(&format!(
            r#"
        label{index}() {{
            return this.$tc('acme.product.label_{index}', 1, {{ value: this.productId }});
        }},"#
        ));
        methods.push_str(&format!(
            r#"
        async loadItem{index}(id) {{
            this.isLoading = true;
            const criteria = new Shopware.Data.Criteria(1, 25);
            const item = await this.productRepository.get(id, Shopware.Context.api, criteria);
            this.$emit('item-loaded', item);
            this.isLoading = false;
            return item;
        }},"#
        ));
    }
    format!(
        r#"import template from './acme-product-detail.html.twig';

const {{ Component, Mixin, Module }} = Shopware;

Module.register('acme-product', {{
    type: 'plugin',
    name: 'acme-product',
    title: 'acme.product.general.title',
    routes: {{
        detail: {{
            component: 'acme-product-detail',
            path: 'detail/:id',
        }},
    }},
}});

Mixin.register('acme-product-mixin', {{
    methods: {{
        formatPrice(value) {{
            return `${{value}} EUR`;
        }},
    }},
}});

Component.register('acme-product-detail', {{
    template,

    inject: ['repositoryFactory', 'acl', 'systemConfigApiService'],

    mixins: [Mixin.getByName('notification'), Mixin.getByName('acme-product-mixin')],

    props: {{
        productId: {{
            type: String,
            required: true,
        }},
        allowEdit: {{
            type: Boolean,
            default: true,
        }},
    }},

    data() {{
        return {{
            isLoading: false,
            product: null,
        }};
    }},

    computed: {{
        productRepository() {{
            return this.repositoryFactory.create('product');
        }},
        canEdit() {{
            return this.acl.can('product.editor') && this.allowEdit;
        }},{computed}
    }},

    watch: {{
        productId(nextId) {{
            if (nextId) {{
                this.loadItem0(nextId);
            }}
        }},
    }},

    methods: {{{methods}
    }},
}});
"#
    )
}

fn admin_twig_source() -> String {
    let mut blocks = String::new();
    for index in 0..24 {
        blocks.push_str(&format!(
            r#"
    {{% block acme_product_detail_section_{index} %}}
    <sw-card
        v-if="product"
        :title="$tc('acme.product.section_{index}')"
        :is-loading="isLoading"
    >
        <sw-button
            v-for="item in items"
            :key="item.id"
            :disabled="!canEdit"
            @click="loadItem{index}(item.id)"
        >
            {{{{ label{index} }}}}
        </sw-button>
    </sw-card>
    {{% endblock %}}"#
        ));
    }
    format!(
        "{{% block acme_product_detail %}}\n<sw-page class=\"acme-product-detail\">\n    <template #content>{blocks}\n    </template>\n</sw-page>\n{{% endblock %}}\n"
    )
}

fn admin_vue_source() -> String {
    let mut rows = String::new();
    for index in 0..16 {
        rows.push_str(&format!(
            "        <sw-label v-if=\"visible\" :variant=\"variant\" @dismiss=\"emit('select', {index})\">{{{{ label }}}}</sw-label>\n"
        ));
    }
    format!(
        r#"<template>
    <div class="acme-badge">
{rows}    </div>
</template>

<script setup lang="ts">
import {{ computed }} from 'vue';

interface Props {{
    label: string;
    variant?: 'info' | 'success' | 'warning';
    visible?: boolean;
}}

const props = withDefaults(defineProps<Props>(), {{
    variant: 'info',
    visible: true,
}});

const emit = defineEmits<{{
    (event: 'select', index: number): void;
}}>();

const summary = computed(() => `${{props.variant}}:${{props.label}}`);
</script>
"#
    )
}

fn admin_parsed_files() -> Vec<ParsedFile> {
    swlsp_app::ensure_parsers_linked();
    let files = vec![
        ParsedFile::from_source(
            "/bench/src/Resources/app/administration/src/module/acme-product/page/acme-product-detail/index.js",
            admin_js_source(),
        ),
        ParsedFile::from_source(
            "/bench/src/Resources/app/administration/src/module/acme-product/page/acme-product-detail/acme-product-detail.html.twig",
            admin_twig_source(),
        ),
        ParsedFile::from_source(
            "/bench/src/Resources/app/administration/src/component/acme-badge/acme-badge.vue",
            admin_vue_source(),
        ),
    ];
    // Pre-parse CSTs so AdminComponentPrepare tracks extraction/encoding rather
    // than JS/Vue/Twig parsing (already benchmarked by `parsers`).
    for file in &files {
        assert!(
            file.syntax_tree().is_some(),
            "expected CST for {}",
            file.path()
        );
    }
    files
}

fn create_plugin_fixture(root: &Path) {
    write_file(
        root,
        "composer.json",
        r#"{"name":"acme/bench-plugin","type":"shopware-platform-plugin","require":{"shopware/core":"6.6.0.0"},"autoload":{"psr-4":{"Acme\\":"src/"}},"extra":{"shopware-plugin-class":"Acme\\AcmePlugin"}}"#,
    );
    write_file(
        root,
        "src/AcmePlugin.php",
        "<?php\nnamespace Acme;\nclass AcmePlugin {}\n",
    );

    let mut services = String::from("<container><services>\n");
    let mut translations = String::from("acme:\n");
    let mut snippets = String::from("{\"acme\": {");
    for index in 0..30 {
        let next = (index + 1) % 30;
        services.push_str(&format!(
            "<service id=\"acme.service_{index}\" class=\"Acme\\Service\\Service{index}\"><argument type=\"service\" id=\"acme.service_{next}\"/></service>\n"
        ));
        write_file(
            root,
            &format!("src/Service/Service{index}.php"),
            &format!(
                r#"<?php
namespace Acme\Service;

class Service{index}
{{
    public function __construct(private readonly Service{next} $delegate) {{}}

    public function run(string $key): string
    {{
        return $this->delegate->format($key);
    }}

    public function format(string $key): string
    {{
        return '{index}:' . $key;
    }}
}}
"#
            ),
        );
        translations.push_str(&format!("  key_{index}: Value {index}\n"));
        snippets.push_str(&format!("\"snippet_{index}\": \"Value {index}\","));
    }
    services.push_str("</services></container>\n");
    snippets.push_str("\"last\": \"Value\"}}\n");

    write_file(root, "src/Resources/config/services.xml", &services);
    write_file(
        root,
        "src/Resources/translations/messages.en.yaml",
        &translations,
    );
    write_file(
        root,
        "src/Resources/snippet/en_GB/messages.en-GB.json",
        &snippets,
    );
    write_file(
        root,
        "src/Resources/views/storefront/page/product-detail.html.twig",
        "{% sw_extends '@Storefront/storefront/base.html.twig' %}\n{% block page_product_detail %}{{ 'acme.snippet_0'|trans }}{% endblock %}\n",
    );
    write_file(
        root,
        "src/Resources/app/administration/src/module/acme-product/page/acme-product-detail/index.js",
        &admin_js_source(),
    );
    write_file(
        root,
        "src/Resources/app/administration/src/module/acme-product/page/acme-product-detail/acme-product-detail.html.twig",
        &admin_twig_source(),
    );
    write_file(
        root,
        "src/Resources/app/administration/src/component/acme-badge/acme-badge.vue",
        &admin_vue_source(),
    );
    write_file(
        root,
        "src/Resources/app/administration/src/module/acme-product/page/acme-product-detail/acme-product-detail.scss",
        ".acme-product-detail { color: $color-darkgray-200; padding: 16px; }\n",
    );
    for index in 0..20 {
        write_file(
            root,
            &format!("src/Resources/public/static/img/icon-{index}.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>\n",
        );
    }
}

fn open_and_index(root: &str, cache_base: &Path) -> Workspace {
    let server = Server::new(None, root, "bench");
    let workspace = Workspace::new_in(&Context::background(), root, &server, cache_base)
        .expect("open workspace");
    workspace
        .file_scanner()
        .index_all(&CancelToken::new())
        .expect("index workspace");
    workspace
}

fn semantic_pack_and_restore(c: &mut Criterion) {
    let documents = php_semantic_documents();
    let target_id = documents[1]
        .symbols
        .iter()
        .find(|symbol| symbol.name.as_str() == "BaseHandler")
        .expect("BaseHandler symbol")
        .id
        .clone();

    let run_once = || {
        let empty_loader: Arc<dyn WorkspaceGraphLoader> = Arc::new(MemoryGraphLoader {
            encoded: HashMap::new(),
        });
        let mut encoded = HashMap::with_capacity(documents.len());
        for document in &documents {
            let (graph, bytes) =
                WorkspaceGraph::project_summary_and_encode(document, empty_loader.clone());
            encoded.insert(graph.path().to_owned(), bytes);
        }

        let loader: Arc<dyn WorkspaceGraphLoader> = Arc::new(MemoryGraphLoader { encoded });
        let store = SemanticStore::new();
        let capacity = WorkspaceRestoreCapacity {
            documents: documents.len(),
            strings: documents.len() * 64,
            types: documents.len() * 16,
        };
        let snapshot = store
            .restore_workspace_graphs_decoded(capacity, |decoder, accept| {
                let paths: Vec<&str> = documents.iter().map(|doc| doc.path.as_str()).collect();
                let mut decoded = Vec::with_capacity(paths.len());
                loader
                    .visit_encoded_graphs(&paths, &mut |_path, bytes| {
                        decoded.push(
                            decoder
                                .decode_summary(bytes, loader.clone())
                                .expect("decode summary"),
                        );
                    })
                    .expect("visit encoded");
                for graph in decoded {
                    accept(graph);
                }
                Ok::<(), swlsp_php_semantic::DecodeError>(())
            })
            .expect("restore graphs");
        let overlay = snapshot.with_document(&documents[2]);
        let refs = overlay.references_to(&target_id);
        let classes = snapshot.class_views("Acme\\Handler\\Handler0");
        let members = classes
            .first()
            .map(|class| snapshot.member_views(class.id(), "handle").len())
            .unwrap_or(0);
        (classes.len(), refs.len(), members)
    };

    let (classes, refs, members) = run_once();
    assert!(classes >= 1, "expected indexed Handler0 class");
    assert!(refs >= 40, "expected references to BaseHandler, got {refs}");
    assert!(members >= 1, "expected handle member view");

    c.bench_function("SemanticPackAndRestore", |b| {
        b.iter(|| std::hint::black_box(run_once()));
    });
}

fn admin_component_prepare(c: &mut Criterion) {
    let cache = tempfile::tempdir().unwrap();
    let store = IndexStore::open(cache.path().join("indexes.db")).unwrap();
    let indexer =
        AdminComponentIndexer::new(&cache.path().to_string_lossy(), Some(&store)).unwrap();
    let files = admin_parsed_files();
    for file in &files {
        assert!(
            indexer.prepare(file).unwrap().is_some(),
            "expected prepared admin output for {}",
            file.path()
        );
    }

    c.bench_function("AdminComponentPrepare", |b| {
        b.iter(|| {
            let mut prepared_count = 0usize;
            for file in &files {
                if indexer
                    .prepare(std::hint::black_box(file))
                    .unwrap()
                    .is_some()
                {
                    prepared_count += 1;
                }
            }
            std::hint::black_box(prepared_count)
        });
    });

    store.close().unwrap();
}

fn workspace_indexing(c: &mut Criterion) {
    let project = tempfile::tempdir().unwrap();
    create_plugin_fixture(project.path());
    let root = project.path().to_string_lossy().into_owned();

    let warm_cache = tempfile::tempdir().unwrap();
    {
        let workspace = open_and_index(&root, warm_cache.path());
        let admin = workspace.services().admin.as_ref().expect("admin indexer");
        assert!(
            !admin
                .get_component("acme-product-detail")
                .expect("query admin component")
                .is_empty(),
            "fixture should index admin component"
        );
        workspace.close_workspace().unwrap();
    }

    let mut group = c.benchmark_group("WorkspaceIndexing");
    group.sample_size(20);
    group.sampling_mode(SamplingMode::Flat);

    group.bench_function("WorkspaceIndexCold", |b| {
        b.iter_batched(
            || tempfile::tempdir().unwrap(),
            |cache| {
                let workspace = open_and_index(&root, cache.path());
                WorkspaceGuard {
                    workspace,
                    _cache: Some(cache),
                }
            },
            BatchSize::PerIteration,
        );
    });

    group.bench_function("WorkspaceOpenWarm", |b| {
        b.iter_batched(
            || (),
            |()| {
                let workspace = open_and_index(&root, warm_cache.path());
                WorkspaceGuard {
                    workspace,
                    _cache: None,
                }
            },
            BatchSize::PerIteration,
        );
    });

    group.finish();
}

criterion_group!(
    benches,
    semantic_pack_and_restore,
    admin_component_prepare,
    workspace_indexing
);
criterion_main!(benches);
