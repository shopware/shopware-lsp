use super::*;
use swlsp_parser_js::syntax::JS_STRING;

type Expected<'a> = (&'a str, Option<(&'a str, &'a [&'a str])>);

fn check(source: &str, expected: &[Expected<'_>]) {
    let tree = swlsp_parser_js::parse(source).tree.root();
    assert_eq!(tree.text().to_string(), source);
    let scopes = JsCriteriaScopes::new(&tree);
    for &(literal, entity) in expected {
        let node = tree
            .descendants()
            .find(|node| node.kind() == JS_STRING && jsquery::string_value(node) == literal)
            .unwrap();
        let expected = entity.map(|(entity, associations)| CriteriaRoot {
            entity: entity.into(),
            associations: associations.iter().map(|s| s.to_string()).collect(),
        });
        assert_eq!(scopes.confirmed_root(&node), expected, "{literal}");
        assert_eq!(js_criteria_root(&node), expected, "{literal}");
    }
}

#[test]
fn fluent_criteria_keep_the_returned_receiver() {
    check(
        r"
        const repo: Repository<'product'> = this.repositoryFactory.create('product');
        const q: Criteria = new Criteria(1, 10).addAssociation('cover').addFields('id', 'productNumber');
        const nested: Criteria = q.getAssociation('cover.media').addFields('url');
        nested.getAssociationCriteria('parent')?.addFields('fileName');
        repo.search(q.addAssociation('manufacturer'));
        repo.searchIds((new Shopware.Data.Criteria()).addFields('active'));
        repo.get(id, context, new Criteria().setTitle('query').addAssociation('options'));
        this.other = new Criteria().addFields('orderNumber');
        this.repositoryFactory.create('order').search(this.other);
    ",
        &[
            ("cover", Some(("product", &[]))),
            ("id", Some(("product", &[]))),
            ("productNumber", Some(("product", &[]))),
            ("url", Some(("product", &["cover", "media"]))),
            ("parent", Some(("product", &["cover", "media"]))),
            ("fileName", Some(("product", &["cover", "media", "parent"]))),
            ("manufacturer", Some(("product", &[]))),
            ("active", Some(("product", &[]))),
            ("options", Some(("product", &[]))),
            ("orderNumber", Some(("order", &[]))),
        ],
    );
}

#[test]
fn only_an_actual_criteria_argument_identifies_its_repository() {
    check(
        r"
        const repo = this.repositoryFactory.create('product');
        const id = new Criteria().addFields('fromId');
        const context = new Criteria().addFields('fromContext');
        const ambiguous = new Criteria().addFields('conditional');
        repo.get(id, context);
        repo.search(new Criteria().addAssociation('valid'), context);
        repo.search(ready ? ambiguous : other);
        const result = valid ? new Criteria().addFields('conditionalValue') : other;
        repo.search(valid);
        repo.search(wrap(new Criteria().addAssociation('wrapped')));
        repo.search(new Criteria().getAssociation('child'));
        const sub = new Criteria().getAssociation('otherChild');
        repo.search(sub);
    ",
        &[
            ("fromId", None),
            ("fromContext", None),
            ("conditional", None),
            ("conditionalValue", None),
            ("valid", Some(("product", &[]))),
            ("wrapped", None),
            ("child", None),
            ("otherChild", None),
        ],
    );
}

#[test]
fn fluent_returns_and_component_searches_use_the_same_receiver() {
    check(
        r"
        const page = {
            query() {
                const q = new Criteria().addAssociation('manufacturer');
                return q.addFields('name', 'productNumber');
            },
            load() {
                return this.repositoryFactory.create('product').search(this.query().setLimit(1));
            },
        };",
        &[
            ("manufacturer", Some(("product", &[]))),
            ("productNumber", Some(("product", &[]))),
        ],
    );
}

#[test]
fn local_criteria_ignore_reassignments_and_shadowed_callback_parameters() {
    check(
        r"
        const repo = this.repositoryFactory.create('product');
        let changed = new Criteria().addFields('earlier');
        changed = new Criteria();
        repo.search(changed);
        const outer = new Criteria().addAssociation('shadowed');
        run((outer) => repo.search(outer));
        function load() { const outer = new Criteria(); repo.search(outer); }
        const captured = new Criteria().addFields('visible');
        run(() => repo.search(captured));
    ",
        &[
            ("earlier", None),
            ("shadowed", None),
            ("visible", Some(("product", &[]))),
        ],
    );
}
