//! Administration code reads entity fields from the PHP definitions.

use super::support::{TestClient, file_uri, workspace_server, write_file};
use serde_json::{Value, json};

const DEFINITIONS: &str = "<?php namespace App;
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
        show() { return |; },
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
    /// Opens the file with `expression` in place of the `|` and asks for
    /// `method` at the `|` of the expression.
    fn ask(&self, method: &str, expression: &str) -> Value {
        let marked = self.source.replace('|', expression);
        let (before, after) = marked.split_once('|').unwrap();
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
        &SCRIPT.replace('|', "1"),
    );
    let template = write_file(root, &format!("{admin}/view.html.twig"), "");
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");

    let editor = |path: &std::path::Path, source: &'static str| {
        let uri = file_uri(path);
        client.open(&uri, 1, &source.replace('|', "1"));
        Editor {
            client: &client,
            uri,
            source,
            version: std::cell::Cell::new(1),
        }
    };
    let twig = editor(&template, "<p>{{ | }}</p>");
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
        source: "|",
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
