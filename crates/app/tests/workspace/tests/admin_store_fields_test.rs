//! Entity fields behind Pinia stores, variables and callback parameters in
//! Administration scripts.

use super::admin_entity_fields_test::DEFINITIONS;
use super::support::{TestClient, file_uri, workspace_server, write_file};
use serde_json::{Value, json};
use std::cell::Cell;

const STORE: &str = "const orderStore = Shopware.Store.register({
    id: 'shopOrder',
    state: () => ({
        product: {} as Entity<'product'>,
        maker: null,
        list: [] as Entity<'product'>[],
    }),
    getters: {
        current: (state) => state.product,
        currentMaker() { return this.current.maker; },
        fromState(state): string { return %; },
    },
    actions: {
        setMaker(maker: Entity<'maker'>) { this.maker = maker; },
        run() { return %; },
    },
});
export default orderStore;
";

const SCRIPT: &str = "import template from './view.html.twig';
import { NAMED_STORE_ID } from '../named.store';
const { mapState } = Shopware.Component.getComponentHelper();
Shopware.Component.register('sw-view', {
    template,
    data() { return { index: 1, columns: [{ label: 'a', width: 1 }] }; },
    computed: {
        ...mapState(() => Shopware.Store.get('shopOrder'), ['product', 'currentMaker']),
        ...mapState(() => Shopware.Store.get(NAMED_STORE_ID), { renamed: 'product' }),
        stored() { return Shopware.Store.get('shopOrder').product; },
    },
    methods: {
        ...mapActions(() => Shopware.Store.get('shopOrder'), ['setMaker']),
        show(parameter: Entity<'maker'>, untyped) { %; },
    },
});
";

pub(super) struct Editor<'a> {
    client: &'a TestClient,
    uri: String,
    source: String,
    version: Cell<i32>,
}

impl<'a> Editor<'a> {
    pub(super) fn open(client: &'a TestClient, path: &std::path::Path, source: String) -> Self {
        let uri = file_uri(path);
        client.open(&uri, 1, &source.replace('%', "1"));
        Self {
            client,
            uri,
            source,
            version: Cell::new(1),
        }
    }

    /// Puts `code` in place of the `%` and asks for `method` at its `|`.
    pub(super) fn ask(&self, method: &str, code: &str) -> Value {
        let (head, tail) = self.source.split_once('%').unwrap();
        let (left, right) = code.split_once('|').unwrap();
        let before = format!("{head}{left}");
        let version = self.version.get() + 1;
        self.version.set(version);
        self.client
            .change(&self.uri, version, &format!("{before}{right}{tail}"));
        self.client.call(
            &format!("textDocument/{method}"),
            json!({
                "textDocument": {"uri": self.uri},
                "position": {
                    "line": before.matches('\n').count(),
                    "character": before.rsplit('\n').next().unwrap().len(),
                },
            }),
        )
    }

    pub(super) fn offers(&self, code: &str, label: &str) -> bool {
        let result = self.ask("completion", code);
        let items = result.get("items").unwrap_or(&result);
        items
            .as_array()
            .into_iter()
            .flatten()
            .any(|item| item["label"] == label)
    }

    #[track_caller]
    pub(super) fn check(&self, code: &str, present: &str, absent: &str) {
        assert!(self.offers(code, present), "{code} misses {present}");
        assert!(!self.offers(code, absent), "{code} offers {absent}");
    }
}

fn with_project(test: impl FnOnce(&TestClient, &std::path::Path)) {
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
    for (path, source) in [
        ("order.store.ts", STORE.replace('%', "1")),
        (
            "named.store.ts",
            "export const NAMED_STORE_ID = 'shopNamed';
export default Shopware.Store.register({
    id: NAMED_STORE_ID,
    state: (): { product: Entity<'product'> } => ({ product: null }),
});
"
            .to_owned(),
        ),
        // Another file registers this one.
        (
            "exported.store.ts",
            "interface ExportedState { product: Entity<'product'> }
export default {
    id: 'shopExported',
    state: (): ExportedState => ({ product: null }),
    actions: {},
};
"
            .to_owned(),
        ),
        (
            "main.ts",
            "import exported from './exported.store';
Shopware.Store.register(exported);
Store.instance.register({ id: 'shopInstance', state: () => ({ maker: {} as Entity<'maker'> }) });
"
            .to_owned(),
        ),
        // A setup store with a declared state.
        (
            "setup.store.ts",
            "import useShop from './use-shop';
export default Shopware.Store.register('shopSetup', useShop);
"
            .to_owned(),
        ),
        (
            "use-shop.ts",
            "interface ShopState { product: null | Entity<'product'> }
const state: ShopState = reactive({ product: null });
export default function useShop() { return { ...toRefs(state) }; }
"
            .to_owned(),
        ),
        ("view/index.ts", SCRIPT.replace('%', "1")),
        ("view/view.html.twig", String::new()),
        ("helper.ts", "1".to_owned()),
    ] {
        write_file(root, &format!("{admin}/{path}"), &source);
    }
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    test(&client, &root.join(admin));
}

#[test]
fn values_of_every_store_have_fields() {
    with_project(|client, admin| {
        // Neither a component nor a store, as in a service.
        let helper = Editor::open(client, &admin.join("helper.ts"), "%\n".to_owned());
        for (code, present, absent) in [
            ("Shopware.Store.get('shopOrder').product.|", "price", "link"),
            ("Store.get('shopOrder').product.maker.|", "link", "price"),
            // The type of what an action writes, and of what a getter returns.
            ("Store.get('shopOrder').maker.|", "link", "price"),
            ("Store.get('shopOrder').current.|", "price", "link"),
            ("Store.get('shopOrder').currentMaker.|", "link", "price"),
            ("Store.get('shopNamed').product.|", "price", "link"),
            ("Store.get('shopExported').product.|", "price", "link"),
            ("Store.get('shopInstance').maker.|", "link", "price"),
            ("Store.get('shopSetup').product.|", "price", "link"),
            ("Store.get(NAMED_STORE_ID).product.|", "price", "link"),
            (
                "const LOCAL_ID = 'shopOrder';\nStore.get(LOCAL_ID).product.|",
                "price",
                "link",
            ),
            (
                "const { Store } = Shopware;\nconst { product } = Store.get('shopOrder');\nrun(!product.|);",
                "price",
                "link",
            ),
            (
                "const store = Store.get('shopOrder');\nstore.|",
                "setMaker",
                "price",
            ),
            (
                "const store = Store.get('shopOrder');\nstore.product.|",
                "price",
                "link",
            ),
            (
                "const { product: item } = Store.get('shopOrder');\nconst { maker } = item;\nmaker.|",
                "link",
                "price",
            ),
        ] {
            helper.check(code, present, absent);
        }
        for code in [
            // Unknown stores, reassigned and shadowed variables stay quiet.
            "Store.get('other').product.|",
            "let item = Store.get('shopOrder').product;\nitem = other;\nitem.|",
            "const item = Store.get('shopOrder').product;\nrun((item) => { item.| });",
            "item.|;\nconst item = Store.get('shopOrder').product;",
        ] {
            assert!(!helper.offers(code, "price"), "{code}");
        }
        let hover = helper
            .ask("hover", "Store.get('shopOrder').product.pri|ce")
            .to_string();
        assert!(hover.contains("price"), "{hover}");
        let definition = helper
            .ask("definition", "Store.get('shopOrder').product.pri|ce")
            .to_string();
        assert!(definition.contains("Definitions.php"), "{definition}");
        let definition = helper
            .ask(
                "definition",
                "const s = Store.get('shopOrder');\ns.setMak|er",
            )
            .to_string();
        assert!(definition.contains("order.store.ts"), "{definition}");
    });
}

#[test]
fn components_know_mapped_stores_and_variables() {
    with_project(|client, admin| {
        let script = Editor::open(client, &admin.join("view/index.ts"), SCRIPT.to_owned());
        for (code, present, absent) in [
            ("this.|", "currentMaker", "price"),
            ("this.|", "setMaker", "price"),
            ("this.product.|", "price", "link"),
            ("this.currentMaker.|", "link", "price"),
            ("this.renamed.|", "price", "link"),
            ("const item = this.stored; item.|", "price", "link"),
            ("const { maker } = this.stored; maker.|", "link", "price"),
            (
                "const outer = this.product; run(() => { const maker = outer.maker; maker.| })",
                "link",
                "price",
            ),
            ("parameter.|", "link", "price"),
            (
                "const typed: Entity<'maker'> = unknown(); typed.|",
                "link",
                "price",
            ),
        ] {
            script.check(code, present, absent);
        }
        assert!(!script.offers("untyped.|", "price"));

        let twig = Editor::open(
            client,
            &admin.join("view/view.html.twig"),
            "{{ % }}".to_owned(),
        );
        twig.check("product.|", "price", "link");
        twig.check("renamed.maker.|", "link", "price");
        // The mapped string is the store's name, so it can't be renamed alone.
        let definition = script.ask("definition", "this.prod|uct").to_string();
        assert!(definition.contains("view/index.ts"), "{definition}");
    });
}

#[test]
fn code_in_a_store_knows_its_own_members() {
    with_project(|client, admin| {
        let path = admin.join("order.store.ts");
        let (head, tail) = STORE.split_once('%').unwrap();
        let getter = Editor::open(client, &path, format!("{head}%{}", tail.replace('%', "1")));
        getter.check("state.|", "maker", "price");
        getter.check("state.product.|", "price", "link");
        getter.check("this.current.|", "price", "link");
        let action = Editor::open(client, &path, format!("{head}1{tail}"));
        action.version.set(100);
        action.check("this.|", "setMaker", "price");
        action.check("this.product.maker.|", "link", "price");
        let hover = action.ask("hover", "this.prod|uct").to_string();
        assert!(hover.contains("Entity<'product'>"), "{hover}");
        let definition = action.ask("definition", "this.setMak|er").to_string();
        let line = STORE
            .lines()
            .position(|line| line.contains("setMaker("))
            .unwrap();
        assert!(
            definition.contains(&format!("\"line\":{line}")),
            "{definition}"
        );
    });
}

#[test]
fn callback_parameters_have_the_type_they_receive() {
    with_project(|client, admin| {
        let script = Editor::open(client, &admin.join("view/index.ts"), SCRIPT.to_owned());
        for (code, present, absent) in [
            // Every list method, with each parameter.
            (
                "this.product.media.forEach((item) => item.|)",
                "position",
                "link",
            ),
            (
                "this.product.media.map(item => { return item.| })",
                "position",
                "link",
            ),
            (
                "this.product.media.find(async (item) => item.|)",
                "position",
                "link",
            ),
            (
                "this.product.media?.some(function (item) { return item.| })",
                "position",
                "link",
            ),
            (
                "this.product.media.sort((a, b) => a.position - b.|)",
                "position",
                "link",
            ),
            (
                "this.product.media.forEach((item, index) => index.|)",
                "toFixed",
                "position",
            ),
            (
                "this.product.media.reduce((sum, item) => sum + item.|, 0)",
                "position",
                "link",
            ),
            (
                "this.product.media.reduce((sum, item) => sum.|, '')",
                "trim",
                "position",
            ),
            (
                "this.product.media.forEach(({ position }) => position.|)",
                "toFixed",
                "link",
            ),
            // Lists behind other expressions.
            (
                "(this.product.media ?? []).forEach((item) => item.|)",
                "position",
                "link",
            ),
            (
                "[...this.product.media].reverse().forEach((item) => item.|)",
                "position",
                "link",
            ),
            (
                "this.product.media.filter((a) => a.id).map((item) => item.|)",
                "position",
                "link",
            ),
            (
                "Object.values(this.product.media).forEach((item) => item.|)",
                "position",
                "link",
            ),
            (
                "const { media } = this.product; media.map((item) => item.|)",
                "position",
                "link",
            ),
            (
                "[{ label: 'a' }].forEach((item) => item.|)",
                "label",
                "position",
            ),
            (
                "this.columns.forEach((column) => column.|)",
                "width",
                "position",
            ),
            (
                "const all = new Map<string, Entity<'maker'>>(); all.forEach((item) => item.|)",
                "link",
                "position",
            ),
            (
                "const all: Record<string, Entity<'maker'>> = {}; Object.entries(all).map(([key, item]) => item.|)",
                "link",
                "position",
            ),
            (
                "for (const item of this.product.media) { item.| }",
                "position",
                "link",
            ),
            // A callback inside another one.
            (
                "run.then(() => { this.product.media.map((item) => { const { id } = item; item.| }) })",
                "position",
                "link",
            ),
            // Promises, also one that a callback returns.
            (
                "this.repositoryFactory.create('product').get(id).then((item) => item.|)",
                "price",
                "link",
            ),
            (
                "const repository = Shopware.Service('repositoryFactory').create('product'); repository.search(all).then((items) => items.first().|)",
                "price",
                "link",
            ),
            (
                "const load: Promise<Entity<'product'>> = run(); load.then((item) => item.maker).then((maker) => maker.|)",
                "link",
                "price",
            ),
            // Any function whose type says what it passes.
            (
                "const bus: { on: (name: string, handler: (item: Entity<'maker'>) => void) => void } = run(); bus.on('a', (item) => item.|)",
                "link",
                "price",
            ),
        ] {
            script.check(code, present, absent);
        }
        for code in [
            "run((item) => item.|)",
            "other.forEach((item) => item.|)",
            "this.product.media.forEach((item: Other) => item.|)",
            "this.product.media.forEach((item) => { run((item) => item.|) })",
            "this.product.media.forEach((item) => { const item = other; item.| })",
            "this.product.media.forEach(run, (item) => item.|)",
        ] {
            assert!(!script.offers(code, "position"), "{code}");
        }
        // The innermost variable of a name counts.
        script.check(
            "const item = this.product; for (const item of this.product.media) { item.| }",
            "position",
            "price",
        );
        let definition = script
            .ask(
                "definition",
                "this.product.media.map((item) => item.posi|tion)",
            )
            .to_string();
        assert!(definition.contains("Definitions.php"), "{definition}");
    });
}

#[test]
fn return_values_follow_local_constants() {
    const COMPONENT: &str = "import type CriteriaType from 'src/core/data/criteria.data';
const { Criteria } = Shopware.Data;
export default {
    data() { return { items: [{ label: 'a' }], order: {} as Entity<'product'> }; },
    computed: {
        product() {
            const state = Shopware.Store.get('shopOrder');
            if (this.inherited) {
                return state.current;
            }
            return state.product;
        },
        bare() { const { product } = Shopware.Store.get('shopOrder'); return product; },
        nested() { const item = this.order; const { maker } = item; return maker; },
        found() { const item = this.order.media.find((entry) => entry.id); return item.position; },
        typed() { const item: Entity<'maker'> = build(); return item; },
        criteria() { const criteria = new Criteria(1, 25); criteria.addFilter(x); return criteria; },
        declared(): CriteriaType { return build(); },
        overridden() { const item = this.order; return item; },
        extended() { return this.order; },
        reassigned() { let item = this.order; item = other; return item; },
        assigned() { let item = null; if (this.a) { item = this.order; } return item; },
        replaced() { let item = this.order.maker; item = this.order; return item; },
        chosen() { return this.a ? this.order : null; },
        config() {
            if (this.a) { return { product: this.order }; }
            const maker = this.order.maker;
            return { maker, title: `${this.a}` };
        },
        columns() {
            // Filled below.
            const columns = [];
            this.items.forEach((item) => { columns.push({ property: item.label, product: this.order }); });
            return columns;
        },
        created() { const items = new EntityCollection('/maker', 'maker', null); return items; },
        unknown() { return new Unknown(); },
        shadowed() { const item = this.order; return this.items.map((item) => item.label); },
        literal() { const item = {}; item.price = 1; return item; },
        inner() { if (this.a) { const item = this.order; } return item; },
    },
    methods: {
        payload(id) { const payload = { id, product: this.order }; payload.maker = this.order.maker; return payload; },
        async load() { const item = await this.order; return item; },
        run() { %; },
    },
};
";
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
        &format!("{admin}/order.store.ts"),
        &STORE.replace('%', "1"),
    );
    write_file(
        root,
        &format!("{admin}/main.ts"),
        "Shopware.Component.register('sw-view', () => import('./view'));\n",
    );
    write_file(
        root,
        &format!("{admin}/overrides.ts"),
        "Shopware.Component.override('sw-view', () => import('./view-override'));\n",
    );
    write_file(
        root,
        &format!("{admin}/view-override/index.ts"),
        "export default {
    computed: {
        overridden() { const item = this.$super('overridden'); item.extra = 1; return item; },
        extended() { return this.$super('extended').maker; },
    },
};
",
    );
    let path = write_file(
        root,
        &format!("{admin}/view/index.ts"),
        &COMPONENT.replace('%', "1"),
    );
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let script = Editor::open(&client, &path, COMPONENT.to_owned());
    for (code, present, absent) in [
        ("this.product.|", "price", "link"),
        ("this.bare.|", "price", "link"),
        ("this.nested.|", "link", "price"),
        ("this.found.|", "toFixed", "price"),
        ("this.typed.|", "link", "price"),
        ("this.criteria.|", "addFilter", "price"),
        ("this.criteria.addFilter(x).|", "addAssociation", "price"),
        ("this.declared.|", "addFilter", "price"),
        ("this.overridden.|", "price", "link"),
        ("this.extended.|", "link", "price"),
        ("this.created.first().|", "link", "price"),
        ("this.shadowed.|", "map", "price"),
        ("this.literal.|", "price", "link"),
        ("this.assigned.|", "price", "link"),
        ("this.replaced.|", "price", "link"),
        ("this.chosen.|", "price", "link"),
        ("this.config.|", "maker", "price"),
        ("this.config.|", "product", "price"),
        ("this.config.maker.|", "link", "price"),
        ("this.config.title.|", "charAt", "price"),
        (
            "this.columns.map((column) => column.|)",
            "property",
            "price",
        ),
        ("this.columns[0].product.|", "price", "link"),
        ("this.payload(1).product.|", "price", "link"),
        ("this.payload(1).maker.|", "link", "price"),
        (
            "const loaded = await this.load(); loaded.|",
            "price",
            "link",
        ),
    ] {
        script.check(code, present, absent);
    }
    for code in ["this.reassigned.|", "this.inner.|", "this.unknown.|"] {
        assert!(!script.offers(code, "price"), "{code}");
    }
}

#[test]
fn reassignable_variables_and_literals_have_types() {
    with_project(|client, admin| {
        let script = Editor::open(client, &admin.join("view/index.ts"), SCRIPT.to_owned());
        for (code, present, absent) in [
            ("let item = this.product; item.|", "price", "link"),
            (
                "let item: Entity<'maker'>; item = build(); item.|",
                "link",
                "price",
            ),
            ("let item; item = this.product; item.|", "price", "link"),
            (
                "let item = null; if (a) { item = this.product; } item.|",
                "price",
                "link",
            ),
            // The last assignment on the way counts.
            (
                "let item = this.product; item = this.product.maker; item.|",
                "link",
                "price",
            ),
            (
                "let item = this.product; item.|; item = this.product.maker;",
                "price",
                "link",
            ),
            (
                "let item = this.product; item = item.maker; item.|",
                "link",
                "price",
            ),
            // A callback runs later.
            (
                "let item = null; run(() => { item.| }); item = this.product;",
                "price",
                "link",
            ),
            (
                "const item = a ? this.product : null; item.|",
                "price",
                "link",
            ),
            (
                "const data = { product: this.product, a: 1 }; data.|",
                "product",
                "price",
            ),
            (
                "const data = { product: this.product, a: 1 }; data.product.|",
                "price",
                "link",
            ),
            (
                "const { product } = { product: this.product }; product.|",
                "price",
                "link",
            ),
            (
                "const data = { ...this.product, a: 1 }; data.|",
                "price",
                "link",
            ),
            ("const data = { ...unknown, b: 1 }; data.|", "b", "key"),
            (
                "const data = {}; data.product = this.product; data.product.|",
                "price",
                "link",
            ),
            (
                "const list = []; list.push(this.product); list[0].|",
                "price",
                "link",
            ),
            (
                "const list = [...this.product.media, x]; list.find((entry) => entry.|)",
                "position",
                "price",
            ),
            (
                "// Comment\nconst item = this.product; item.|",
                "price",
                "link",
            ),
        ] {
            script.check(code, present, absent);
        }
        for code in [
            "let item = this.product; item = other(); item.|",
            "let item = this.product; { let item = other(); item.| }",
            "let item = this.product; run((item) => { item.| });",
            "let item = other(); run(() => { let item; item = this.product; }); item.|",
            "const item = this.product; { let item; item.| }",
        ] {
            assert!(!script.offers(code, "price"), "{code}");
        }
    });
}
