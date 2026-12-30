//! Administration code reads entity fields from the PHP definitions.

use super::support::{TestClient, file_uri, workspace_server, write_file};
use serde_json::{Value, json};

pub(super) const DEFINITIONS: &str = "<?php namespace App;
class ProductDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'product';
    protected function defineFields(): FieldCollection {
        return new FieldCollection([
            new IdField('id', 'id'),
            new TranslatedField('name'),
            new PriceField('price', 'price'),
            new FkField('maker_id', 'makerId', MakerDefinition::class),
            new ManyToOneAssociationField('maker', 'maker_id', MakerDefinition::class),
            new OneToManyAssociationField('media', MediaDefinition::class, 'product_id'),
        ]);
    }
}
class ProductTranslationDefinition extends EntityTranslationDefinition {
    public const ENTITY_NAME = 'product_translation';
    protected function getParentDefinitionClass(): string { return ProductDefinition::class; }
    protected function defineFields(): FieldCollection {
        return new FieldCollection([new StringField('name', 'name'), new CustomFields()]);
    }
}
class MakerDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'maker';
    protected function defineFields(): FieldCollection {
        return new FieldCollection([new IdField('id', 'id'), new StringField('link', 'link')]);
    }
}
class MediaDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'media';
    protected function defineFields(): FieldCollection {
        return new FieldCollection([new IdField('id', 'id'), new IntField('position', 'position')]);
    }
}
class ProductExtension extends EntityExtension {
    public function extendFields(FieldCollection $collection): void {
        $collection->add(new OneToOneAssociationField('badge', 'id', 'product_id', MakerDefinition::class));
    }
    public function getEntityName(): string { return 'product'; }
}
";

const SCRIPT: &str = "import template from './view.html.twig';
Shopware.Component.register('sw-view', {
    template,
    data() { return { product: null }; },
    computed: { productRepository() { return this.repositoryFactory.create('product'); } },
    methods: {
        async load() { this.product = await this.productRepository.get('1'); },
        show() { return %; },
    },
});
";

struct Editor<'a> {
    client: &'a TestClient,
    uri: String,
    source: &'static str,
    version: std::cell::Cell<i32>,
}

impl Editor<'_> {
    /// Opens the file with `expression` in place of the `%` and asks for
    /// `method` at the `|` of the expression.
    fn ask(&self, method: &str, expression: &str) -> Value {
        let (head, tail) = self.source.split_once('%').unwrap();
        let (left, right) = expression.split_once('|').unwrap();
        let before = format!("{head}{left}");
        let after = format!("{right}{tail}");
        self.version.set(self.version.get() + 1);
        self.client
            .change(&self.uri, self.version.get(), &format!("{before}{after}"));
        let line = before.matches('\n').count();
        let character = before.rsplit('\n').next().unwrap().len();
        self.client.call(
            &format!("textDocument/{method}"),
            json!({
                "textDocument": {"uri": self.uri},
                "position": {"line": line, "character": character},
            }),
        )
    }

    fn labels(&self, expression: &str) -> Vec<String> {
        let result = self.ask("completion", expression);
        let items = result.get("items").unwrap_or(&result);
        items
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| item["label"].as_str().unwrap().to_owned())
            .collect()
    }
}

#[test]
fn entity_fields_come_from_php_definitions() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let definitions = write_file(root, "src/Definitions.php", DEFINITIONS);
    let admin = "src/Resources/app/administration/src/view";
    let script = write_file(
        root,
        &format!("{admin}/index.js"),
        &SCRIPT.replace('%', "1"),
    );
    let template = write_file(root, &format!("{admin}/view.html.twig"), "");
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");

    let editor = |path: &std::path::Path, source: &'static str| {
        let uri = file_uri(path);
        client.open(&uri, 1, &source.replace('%', "1"));
        Editor {
            client: &client,
            uri,
            source,
            version: std::cell::Cell::new(1),
        }
    };
    let twig = editor(&template, "<p>{{ % }}</p>");
    let js = editor(&script, SCRIPT);
    for (editor, this) in [(&twig, ""), (&js, "this.")] {
        for (expression, present, absent) in [
            ("product.|", "price", "badge"),
            ("product.|", "createdAt", "link"),
            ("product.|", "isNew", "position"),
            ("product.maker.|", "link", "price"),
            ("product.maker?.|", "link", "price"),
            ("product.media.|", "getIds", "position"),
            ("product.media.first().|", "position", "price"),
            ("product.price[0].|", "gross", "price"),
            ("product.translated.|", "name", "price"),
            ("product.extensions.|", "badge", "price"),
            ("product.extensions.badge.|", "link", "badge"),
        ] {
            let expression = format!("{this}{expression}");
            let labels = editor.labels(&expression);
            assert!(
                labels.contains(&present.to_owned()),
                "{expression}: {labels:?}"
            );
            assert!(
                !labels.contains(&absent.to_owned()),
                "{expression}: {labels:?}"
            );
        }
        let expression = format!("{this}product.maker.li|nk");
        let hover = editor.ask("hover", &expression);
        let text = hover["contents"]["value"].as_str().unwrap();
        assert!(
            text.contains("link`: `string`") && text.contains("Entity<'maker'>"),
            "{expression}: {text}"
        );
        let definition = editor.ask("definition", &expression);
        assert_eq!(definition[0]["uri"], file_uri(&definitions), "{expression}");
        let line = DEFINITIONS
            .lines()
            .position(|line| line.contains("'link'"))
            .unwrap();
        assert_eq!(definition[0]["range"]["start"]["line"], line);
    }
    assert!(js.labels("other.product.|").is_empty());

    // A changed definition reaches types that were inferred before.
    std::fs::write(
        &definitions,
        DEFINITIONS.replace("'link', 'link'", "'link', 'website'"),
    )
    .unwrap();
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes": [{"uri": file_uri(&definitions), "type": 2}]}),
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let labels = js.labels("this.product.maker.|");
        if labels.contains(&"website".to_owned()) {
            assert!(!labels.contains(&"link".to_owned()), "{labels:?}");
            break;
        }
        assert!(std::time::Instant::now() < deadline, "{labels:?}");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    client.shutdown().unwrap();
}

const GRID: &str = r#"<table><tr v-for="item in records">
<slot :name="`column-${column.property}`" v-bind="{ item, column }"></slot>
<slot name="actions" :item="item"></slot>
</tr></table>"#;

const LIST: &str = "import template from './list.html.twig';
Shopware.Component.register('sw-list', {
    template,
    data() { return { products: null, untyped: null, options: [{ value: 1, label: 'One' }] }; },
    computed: { productRepository() { return this.repositoryFactory.create('product'); } },
    methods: {
        async load() { this.products = await this.productRepository.search(this.criteria); },
    },
});
";

/// List components are written once for every entity, so `item` gets its type
/// from what a template passes to them.
#[test]
fn grid_slot_items_have_the_type_of_the_passed_list() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let definitions = write_file(root, "src/Definitions.php", DEFINITIONS);
    let admin = "src/Resources/app/administration/src";
    write_file(root, &format!("{admin}/grid/grid.html.twig"), GRID);
    for (name, props) in [
        (
            "sw-grid",
            "dataSource: { type: Array }, repository: { type: Object }",
        ),
        (
            "sw-select",
            "entity: { type: String }, options: { type: Array }",
        ),
        ("sw-tree-entry", "item: { type: Object }"),
        ("sw-plain", "title: { type: String }"),
    ] {
        write_file(
            root,
            &format!("{admin}/grid/{name}.js"),
            &format!(
                "import template from './grid.html.twig';
Shopware.Component.register('{name}', {{ template, props: {{ {props} }} }});"
            ),
        );
    }
    write_file(root, &format!("{admin}/list/index.js"), LIST);
    let template = write_file(root, &format!("{admin}/list/list.html.twig"), "");
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");

    let uri = file_uri(&template);
    client.open(&uri, 1, "");
    let editor = Editor {
        client: &client,
        uri,
        source: "%",
        version: std::cell::Cell::new(1),
    };
    let slot = |tag: &str, scope: &str, body: &str| {
        format!("<{tag}><template #column-name=\"{scope}\">{{{{ {body} }}}}</template></sw-x>")
            .replace("sw-x", tag.split(' ').next().unwrap())
    };
    let grid = r#"sw-grid :data-source="products""#;
    for (tag, scope, body, present) in [
        (grid, "{ item }", "item.|", Some("price")),
        (grid, "{ item, column }", "item.maker.|", Some("link")),
        (grid, "{ item: product }", "product.|", Some("price")),
        (grid, "props", "props.item.|", Some("price")),
        (grid, "props", "props.item.maker.|", Some("link")),
        (grid, "{ item }", "column.|", None),
        // An untyped list falls back to the repository.
        (
            r#"sw-grid :data-source="untyped" :repository="productRepository""#,
            "{ item }",
            "item.|",
            Some("price"),
        ),
        (
            r#"sw-select entity="maker""#,
            "{ item }",
            "item.|",
            Some("link"),
        ),
        (
            r#"sw-select :entity="'maker'""#,
            "{ item }",
            "item.|",
            Some("link"),
        ),
        (
            r#"sw-select :options="options""#,
            "{ item }",
            "item.|",
            Some("label"),
        ),
        (
            r#"sw-tree-entry v-for="entry in products" :item="entry""#,
            "{ item }",
            "item.|",
            Some("price"),
        ),
        (
            r#"sw-grid :data-source="untyped""#,
            "{ item }",
            "item.|",
            None,
        ),
        (
            r#"sw-grid @data-source="products""#,
            "{ item }",
            "item.|",
            None,
        ),
        // Not a prop of this component.
        (r#"sw-plain :items="products""#, "{ item }", "item.|", None),
    ] {
        let labels = editor.labels(&slot(tag, scope, body));
        match present {
            Some(field) => assert!(
                labels.contains(&field.to_owned()),
                "{tag} {scope} {body}: {labels:?}"
            ),
            None => assert!(labels.is_empty(), "{tag} {scope} {body}: {labels:?}"),
        }
    }

    // Scopes nest: a slot local shadows an alias, an alias shadows a slot
    // local, and both see the types around them.
    for (body, present, absent) in [
        (
            r#"<p v-for="medium in item.media">{{ medium.| }}</p>"#,
            "position",
            "price",
        ),
        (
            r#"<p v-for="item in item.media">{{ item.| }}</p>"#,
            "position",
            "price",
        ),
        (
            r#"<sw-grid :data-source="item.media"><template #actions="{ item }">{{ item.| }}</template></sw-grid>"#,
            "position",
            "price",
        ),
    ] {
        let source =
            format!("<{grid}><template #actions=\"{{ item }}\">{body}</template></sw-grid>");
        let labels = editor.labels(&source);
        assert!(labels.contains(&present.to_owned()), "{body}: {labels:?}");
        assert!(!labels.contains(&absent.to_owned()), "{body}: {labels:?}");
    }

    // The inner grid reads the outer `item`, whatever its own local is called.
    for (scope, body, type_) in [
        ("{ item }", "it|em", "Entity<'media'>"),
        ("item", "item.item.posi|tion", "`number`"),
    ] {
        let hover = editor.ask(
            "hover",
            &format!("<{grid}><template #actions=\"{{ item }}\"><sw-grid :data-source=\"item.media\"><template #actions=\"{scope}\">{{{{ {body} }}}}</template></sw-grid></template></sw-grid>"),
        );
        let text = hover["contents"]["value"].as_str().unwrap_or_default();
        assert!(text.contains(type_), "{scope}: {text}");
    }
    let hover = editor.ask("hover", &slot(grid, "{ item }", "it|em.price"));
    let text = hover["contents"]["value"].as_str().unwrap();
    assert!(text.contains("Entity<'product'>"), "{text}");
    for (scope, body) in [
        ("{ item }", "item.maker.li|nk"),
        ("props", "props.item.maker.li|nk"),
    ] {
        let hover = editor.ask("hover", &slot(grid, scope, body));
        let text = hover["contents"]["value"].as_str().unwrap();
        assert!(text.contains("`string`"), "{body}: {text}");
        let definition = editor.ask("definition", &slot(grid, scope, body));
        assert_eq!(definition[0]["uri"], file_uri(&definitions), "{body}");
    }
    client.shutdown().unwrap();
}

const REPOSITORIES: &str = "Shopware.Component.register('sw-repositories', {
    props: { customer: { type: Object } },
    data() { return { product: null, list: null, loaded: null }; },
    computed: {
        productRepository() { return this.repositoryFactory.create('product'); },
        guarded() {
            if (this.product) {
                return this.repositoryFactory.create(
                    this.product.media.entity,
                    this.product.media.source,
                );
            }
            return null;
        },
        optional() { return this.repositoryFactory.create(this.product?.media?.entity); },
        collection() { return this.repositoryFactory.create(this.list.entity); },
        fallback() { return this.repositoryFactory.create(this.customer?.x?.entity ?? 'maker'); },
        either() { return this.repositoryFactory.create(this.product.media.entity || this.list.entity); },
        conflict() { return this.repositoryFactory.create(this.product.media.entity || this.product.entity); },
        unknown() { return this.repositoryFactory.create(this.customer.x.entity); },
        id() { return this.repositoryFactory.create(this.product.id); },
    },
    methods: {
        async load() {
            this.product = await this.productRepository.get('1');
            this.list = await this.guarded.search(this.criteria);
            this.loaded = await this.guarded.get('1');
        },
        show() { return %; },
    },
});
";

/// `create(this.product.media.entity, …)` names the entity as well as a
/// literal does.
#[test]
fn repositories_of_associations_know_their_entity() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    write_file(root, "src/Definitions.php", DEFINITIONS);
    let script = write_file(
        root,
        "src/Resources/app/administration/src/repositories.js",
        &REPOSITORIES.replace('%', "1"),
    );
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");

    let uri = file_uri(&script);
    client.open(&uri, 1, &REPOSITORIES.replace('%', "1"));
    let editor = Editor {
        client: &client,
        uri,
        source: REPOSITORIES,
        version: std::cell::Cell::new(1),
    };
    for (member, entity) in [
        ("guarded", Some("media")),
        ("optional", Some("media")),
        ("collection", Some("media")),
        ("fallback", Some("maker")),
        ("either", Some("media")),
        ("conflict", None),
        ("unknown", None),
        ("id", None),
    ] {
        let hover = editor.ask("hover", &format!("this.{member}.sea|rch"));
        let text = hover["contents"]["value"].as_str().unwrap_or_default();
        match entity {
            Some(entity) => assert!(
                text.contains(&format!("Repository<'{entity}'>")),
                "{member}: {text}"
            ),
            None => assert!(!text.contains("Repository<"), "{member}: {text}"),
        }
    }
    for expression in ["this.loaded.|", "this.list.first().|"] {
        let labels = editor.labels(expression);
        assert!(
            labels.contains(&"position".to_owned()),
            "{expression}: {labels:?}"
        );
    }
    client.shutdown().unwrap();
}

#[test]
fn object_props_have_the_type_parent_templates_pass() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    write_file(root, "src/Definitions.php", DEFINITIONS);
    let admin = "src/Resources/app/administration/src";
    let component = |name: &str, props: &str, template: &str| {
        write_file(
            root,
            &format!("{admin}/{name}/index.js"),
            &format!(
                "import template from './{name}.html.twig';
Shopware.Component.register('{name}', {{
    template,
    props: {{ {props} }},
    computed: {{ makerOfProp() {{ return this.product.maker; }} }},
}});
"
            ),
        );
        write_file(root, &format!("{admin}/{name}/{name}.html.twig"), template)
    };
    write_file(
        root,
        &format!("{admin}/sw-page/index.js"),
        "import template from './sw-page.html.twig';
Shopware.Component.register('sw-page', {
    template,
    data() { return { product: null, maker: null }; },
    computed: {
        products() { return this.repositoryFactory.create('product'); },
        makers() { return this.repositoryFactory.create('maker'); },
    },
    methods: {
        async load() {
            this.product = await this.products.get('1');
            this.maker = await this.makers.get('1');
        },
    },
});
",
    );
    write_file(
        root,
        &format!("{admin}/sw-page/sw-page.html.twig"),
        r#"<sw-tab :product="product" />
<sw-media v-for="entry in product.media" :medium="entry" />
<sw-mixed :value="product" /><sw-mixed :value="maker" />
<sw-guess :value="product" /><sw-guess :value="load(1)" />
<sw-other #default="{ entry }"><sw-guess v-for="part in entry.parts" :value="part" /></sw-other>
<sw-ping :product="product" />"#,
    );
    let open = "product: { type: Object, required: true }";
    let tab = component("sw-tab", open, r#"<sw-form :product="product" />"#);
    let form = component("sw-form", open, "");
    let medium = component("sw-media", "medium: { type: Object }", "");
    let mixed = component("sw-mixed", "value: { type: Object }", "");
    let guess = component("sw-guess", "value: { type: Object }", "");
    // Two components that render each other, and one that renders itself.
    let ping = component(
        "sw-ping",
        open,
        r#"<sw-ping :product="product" /><sw-pong :product="product" />"#,
    );
    let pong = component("sw-pong", open, r#"<sw-pong :product="product" />"#);
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");

    let labels = |path: &std::path::Path, source: &'static str, expression: &str| {
        let uri = file_uri(path);
        client.open(&uri, 1, &source.replace('%', "1"));
        Editor {
            client: &client,
            uri,
            source,
            version: std::cell::Cell::new(1),
        }
        .labels(expression)
    };
    for (path, expression, present) in [
        (&tab, "product.|", "price"),
        (&tab, "makerOfProp.|", "link"),
        (&form, "product.|", "price"),
        (&form, "product.maker.|", "link"),
        (&medium, "medium.|", "position"),
        (&ping, "product.|", "price"),
        (&pong, "product.|", "price"),
    ] {
        let labels = labels(path, "<p>{{ % }}</p>", expression);
        assert!(
            labels.iter().any(|label| label == present),
            "{path:?} {expression}: {labels:?}"
        );
    }
    for path in [&mixed, &guess] {
        let labels = labels(path, "<p>{{ % }}</p>", "value.|");
        assert!(
            !labels
                .iter()
                .any(|label| label == "price" || label == "link"),
            "{path:?}: {labels:?}"
        );
    }
}

#[test]
fn routed_components_have_the_type_the_router_view_passes() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    write_file(root, "src/Definitions.php", DEFINITIONS);
    let admin = "src/Resources/app/administration/src";
    write_file(
        root,
        &format!("{admin}/module/index.js"),
        "Shopware.Module.register('sw-product', {
    routes: {
        detail: {
            component: 'sw-page',
            path: 'detail/:id',
            children: {
                base: { component: 'sw-base', path: 'base' },
                nested: { component: 'sw-nested', path: 'nested', children: {
                    leaf: { component: 'sw-leaf', path: 'leaf' },
                } },
            },
        },
        create: {
            component: 'sw-create',
            path: 'create',
            children: { base: { component: 'sw-create-base', path: 'base' } },
        },
        other: { component: 'sw-elsewhere', path: 'other' },
    },
});
",
    );
    let page = "import template from './sw-page.html.twig';
Shopware.Component.register('sw-page', {
    template,
    data() { return { product: null }; },
    computed: { products() { return this.repositoryFactory.create('product'); } },
    methods: { async load() { this.product = await this.products.get('1'); } },
});
";
    write_file(root, &format!("{admin}/sw-page/index.js"), page);
    write_file(
        root,
        &format!("{admin}/sw-create/index.js"),
        "Shopware.Component.extend('sw-create', 'sw-page', {});",
    );
    write_file(
        root,
        &format!("{admin}/sw-page/sw-page.html.twig"),
        r#"<router-view v-slot="{ Component }"><component :is="Component" :product="product" /></router-view>"#,
    );
    let component = |name: &str, template: &str| {
        write_file(
            root,
            &format!("{admin}/{name}/index.js"),
            &format!(
                "import template from './{name}.html.twig';
Shopware.Component.register('{name}', {{ template, props: {{ product: {{ type: Object }} }} }});
"
            ),
        );
        write_file(root, &format!("{admin}/{name}/{name}.html.twig"), template)
    };
    let known = [
        component("sw-base", ""),
        component("sw-nested", r#"<router-view :product="product.maker" />"#),
        component("sw-create-base", ""),
    ];
    let leaf = component("sw-leaf", "");
    let elsewhere = component("sw-elsewhere", "");
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");

    let labels = |path: &std::path::Path| {
        let uri = file_uri(path);
        client.open(&uri, 1, "<p>{{ 1 }}</p>");
        Editor {
            client: &client,
            uri,
            source: "<p>{{ % }}</p>",
            version: std::cell::Cell::new(1),
        }
        .labels("product.|")
    };
    for path in &known {
        let labels = labels(path);
        assert!(labels.contains(&"price".to_owned()), "{path:?}: {labels:?}");
    }
    // The child of a child gets what its own parent passes.
    let of_leaf = labels(&leaf);
    assert!(of_leaf.contains(&"link".to_owned()), "{of_leaf:?}");
    assert!(!of_leaf.contains(&"price".to_owned()), "{of_leaf:?}");
    let of_elsewhere = labels(&elsewhere);
    assert!(
        !of_elsewhere.contains(&"price".to_owned()),
        "{of_elsewhere:?}"
    );
}

#[test]
fn template_string_interpolations_are_code() {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    write_file(root, "src/Definitions.php", DEFINITIONS);
    let admin = "src/Resources/app/administration/src/view";
    let saved = "`#${this.product.maker.link}`";
    let script = write_file(
        root,
        &format!("{admin}/index.js"),
        &SCRIPT.replace('%', saved),
    );
    write_file(root, &format!("{admin}/view.html.twig"), "");
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");

    let uri = file_uri(&script);
    client.open(&uri, 1, &SCRIPT.replace('%', saved));
    let js = Editor {
        client: &client,
        uri: uri.clone(),
        source: SCRIPT,
        version: std::cell::Cell::new(1),
    };
    for (expression, present, absent) in [
        ("`#${this.|}`", "product", "price"),
        ("`#${this.product.|}`", "price", "link"),
        (
            "`#${this.product.maker.|} of ${this.product.name}`",
            "link",
            "price",
        ),
        (
            "`${this.product.name}: ${this.product.maker.li|}`",
            "link",
            "price",
        ),
        ("`a ${ok ? `b ${this.product.|}` : ''}`", "price", "link"),
    ] {
        let labels = js.labels(expression);
        assert!(
            labels.iter().any(|label| label == present),
            "{expression}: {labels:?}"
        );
        assert!(
            !labels.iter().any(|label| label == absent),
            "{expression}: {labels:?}"
        );
    }
    // The text around the code is no code.
    for expression in [
        "`this.product.| ${this.product.name}`",
        "`\\${this.product.|}`",
    ] {
        let labels = js.labels(expression);
        assert!(
            !labels.iter().any(|label| label == "price"),
            "{expression}: {labels:?}"
        );
    }

    let expression = "`#${this.pro|duct.maker.link}`";
    let hover = js.ask("hover", expression);
    assert!(hover.to_string().contains("product"), "{hover}");
    let line = SCRIPT
        .lines()
        .position(|line| line.contains("data()"))
        .unwrap();
    let definition = js.ask("definition", expression).to_string();
    assert!(definition.contains("index.js"), "{definition}");
    assert!(
        definition.contains(&format!("\"line\":{line}")),
        "{definition}"
    );
    let link = js
        .ask("definition", "`#${this.product.maker.li|nk}`")
        .to_string();
    assert!(link.contains("Definitions.php"), "{link}");

    // A computed value used only inside a template string is found there.
    let source = SCRIPT.replace('%', "`${this.productRepository}`");
    client.change(&uri, 100, &source);
    let before = &source[..source.find("productRepository()").unwrap()];
    let references = client.call(
        "textDocument/references",
        json!({
            "textDocument": {"uri": uri},
            "position": {
                "line": before.matches('\n').count(),
                "character": before.rsplit('\n').next().unwrap().len() + 1,
            },
            "context": {"includeDeclaration": false},
        }),
    );
    let line = SCRIPT
        .lines()
        .position(|line| line.contains("show()"))
        .unwrap();
    assert!(
        references
            .as_array()
            .unwrap()
            .iter()
            .any(|location| location["range"]["start"]["line"] == line),
        "{references}"
    );
}
