use std::sync::Arc;

use swlsp_admin::AdminComponentIndexer;
use swlsp_extension::ExtensionIndexer;
use swlsp_ide::codelens::testing::*;
use swlsp_indexer::Indexer;

use super::*;

// -- admin components --

#[test]
fn admin_component_code_lenses_link_definitions_templates_and_extensions() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let index = Arc::new(AdminComponentIndexer::new(&p(&root.join("cache")), None).unwrap());
    let admin_root = root.join("src/Administration/Resources/app/administration/src");
    let component_dir = admin_root.join("app/component/sw-card");
    let template_path = component_dir.join("sw-card.html.twig");
    let template_source = "<div><slot name=\"actions\"></slot></div>";
    write(&template_path, template_source);
    let base_path = component_dir.join("index.js");
    let base_source = "\nimport template from './sw-card.html.twig';\nComponent.register('sw-card', {\n    template,\n    props: { title: String },\n});";
    let extension_path = admin_root.join("extension/sw-card/index.js");
    let extension_source = "Component.override('sw-card', {\n    props: { subtitle: String },\n});";
    index.index(&parsed(&base_path, base_source)).unwrap();
    index
        .index(&parsed(&extension_path, extension_source))
        .unwrap();
    let provider = AdminComponentCodeLensProvider::new(Some(index));

    let base = lenses_for(&provider, &base_path, base_source);
    assert_eq!(
        sorted(titles(&base)),
        vec!["Open component extensions", "Open component template"]
    );
    assert_eq!(
        targets(by_title(&base, "Open component template")),
        vec![target(&template_path, 1)]
    );
    assert_eq!(
        targets(by_title(&base, "Open component extensions")),
        vec![target(&extension_path, 1)]
    );

    let extension = lenses_for(&provider, &extension_path, extension_source);
    assert_eq!(titles(&extension), vec!["Open base component"]);
    assert_eq!(targets(&extension[0]), vec![target(&base_path, 3)]);

    let template = lenses_for(&provider, &template_path, template_source);
    assert_eq!(
        sorted(titles(&template)),
        vec![
            "Open component extensions",
            "Open sw-card component definition"
        ]
    );
    assert_eq!(
        targets(by_title(&template, "Open sw-card component definition")),
        vec![target(&base_path, 3)]
    );
}

// -- block collisions --

const ADMIN: &str = "Resources/app/administration/src";
const CARD: &str = "{% block outer %}<div>{% block buy %}core{% endblock %}</div>{% endblock %}\n{% block other %}{% endblock %}\n";

fn overriding(body: &str) -> String {
    format!("\n{{% block buy %}}{body}{{% endblock %}}\n")
}

/// Indexes one `sw-card` registration with a template per source root and
/// returns the collision lenses of the first template.
fn card_lenses(
    root: &std::path::Path,
    registrations: &[(&str, &str, String)],
) -> Vec<swlsp_lsp_protocol::CodeLens> {
    let components = Arc::new(AdminComponentIndexer::new(&p(&root.join("cache")), None).unwrap());
    let extensions = Arc::new(ExtensionIndexer::new(root.join("cache"), None).unwrap());
    for (package, call, template) in registrations {
        let directory = root.join(package).join(ADMIN).join("sw-card");
        write(&directory.join("sw-card.html.twig"), template);
        components
            .index(&parsed(&directory.join("sw-card.html.twig"), template))
            .unwrap();
        let script = format!(
            "import template from './sw-card.html.twig';\nShopware.Component.{call}, {{ template }});"
        );
        components
            .index(&parsed(&directory.join("index.js"), &script))
            .unwrap();
    }
    // The class names the extension, not its directory.
    let class = "<?php\nnamespace Beta;\nclass BetaPayment extends \\Shopware\\Core\\Framework\\Plugin {}\n";
    extensions
        .index(&parsed(
            &root.join("custom/plugins/Beta/src/BetaPayment.php"),
            class,
        ))
        .unwrap();
    let (package, _, template) = &registrations[0];
    lenses_for(
        &AdminBlockCollisionCodeLensProvider::new(components, Some(extensions)),
        &template_path(root, package),
        template,
    )
}

fn template_path(root: &std::path::Path, package: &str) -> std::path::PathBuf {
    root.join(package)
        .join(ADMIN)
        .join("sw-card/sw-card.html.twig")
}

const CORE: &str = "src/Administration";
const MINE: &str = "custom/plugins/Mine/src";
const ALPHA: &str = "custom/plugins/Alpha/src";
const BETA: &str = "custom/plugins/Beta/src";
const REGISTER: &str = "register('sw-card'";
const OVERRIDE: &str = "override('sw-card'";

#[test]
fn block_lens_names_the_other_extensions_overriding_it() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let lenses = card_lenses(
        root,
        &[
            (MINE, OVERRIDE, overriding("{% parent %}mine")),
            (CORE, REGISTER, CARD.to_owned()),
            (ALPHA, OVERRIDE, overriding("<p>{% parent() %}</p>")),
            (BETA, OVERRIDE, overriding("beta")),
        ],
    );
    assert_eq!(
        titles(&lenses),
        ["Also overridden by BetaPayment (without parent()) and Alpha"]
    );
    assert_eq!(lenses[0].range.start.line, 1);
    assert_eq!(lenses[0].range.start.character, 9);
    assert_eq!(
        targets(&lenses[0]),
        [
            target(&template_path(root, ALPHA), 2),
            target(&template_path(root, BETA), 2),
        ]
    );
}

#[test]
fn block_lens_names_the_overrides_of_the_original() {
    let root = tempfile::tempdir().unwrap();
    let lenses = card_lenses(
        root.path(),
        &[
            (CORE, REGISTER, CARD.to_owned()),
            (ALPHA, OVERRIDE, overriding("{% parent %}")),
        ],
    );
    assert_eq!(titles(&lenses), ["Overridden by Alpha"]);
}

#[test]
fn block_lens_tells_when_the_own_override_has_no_parent_call() {
    let root = tempfile::tempdir().unwrap();
    let lenses = card_lenses(
        root.path(),
        &[
            // Shopware ignores this Storefront syntax.
            (MINE, OVERRIDE, overriding("{{ parent() }}")),
            (CORE, REGISTER, CARD.to_owned()),
            (ALPHA, OVERRIDE, overriding("{% parent %}")),
        ],
    );
    assert_eq!(
        titles(&lenses),
        ["Also overridden by Alpha, no parent() here"]
    );
}

#[test]
fn block_lens_needs_an_override_of_the_same_block() {
    let root = tempfile::tempdir().unwrap();
    let lenses = card_lenses(
        root.path(),
        &[
            (MINE, OVERRIDE, overriding("mine")),
            // The original is no collision.
            (CORE, REGISTER, CARD.to_owned()),
            // A new block inside another one replaces nothing.
            (
                ALPHA,
                OVERRIDE,
                "{% block other %}{% block buy %}{% endblock %}{% endblock %}".to_owned(),
            ),
            // Another component with the block of the one it extends.
            (BETA, "extend('beta-card', 'sw-card'", overriding("beta")),
        ],
    );
    assert_eq!(titles(&lenses), Vec::<String>::new());
}

#[test]
fn block_lens_follows_the_configuration_of_an_override() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let index = Arc::new(AdminComponentIndexer::new(&p(&root.join("cache")), None).unwrap());
    let import = "import template from './sw-card.html.twig';\n";
    for (package, file, script) in [
        (
            CORE,
            "index.js",
            format!("{import}Shopware.Component.register('sw-card', {{ template }});"),
        ),
        (
            ALPHA,
            "index.ts",
            format!(
                "{import}const config: ThisType<Card> = {{ template }};\nShopware.Component.override('sw-card', config);"
            ),
        ),
        (
            BETA,
            "index.js",
            format!(
                "{import}export default Shopware.Component.wrapComponentConfig({{ template }});"
            ),
        ),
        (
            BETA,
            "main.js",
            "Shopware.Component.override('sw-card', import('./index'));".to_owned(),
        ),
        // Its blocks are not known, and those of the others are not its own.
        (
            MINE,
            "index.js",
            "import config from 'elsewhere';\nShopware.Component.override('sw-card', config);"
                .to_owned(),
        ),
    ] {
        let directory = root.join(package).join(ADMIN).join("sw-card");
        let template = if package == CORE {
            CARD.to_owned()
        } else {
            overriding("{% parent %}")
        };
        write(&directory.join("sw-card.html.twig"), &template);
        index
            .index(&parsed(&directory.join("sw-card.html.twig"), &template))
            .unwrap();
        write(&directory.join(file), &script);
        index
            .index(&parsed(&directory.join(file), &script))
            .unwrap();
    }
    let provider = AdminBlockCollisionCodeLensProvider::new(index.clone(), None);
    let lenses = lenses_for(&provider, &template_path(root, CORE), CARD);
    assert_eq!(titles(&lenses), ["Overridden by Alpha and Beta"]);
    assert_eq!(
        targets(&lenses[0]),
        [
            target(&template_path(root, ALPHA), 2),
            target(&template_path(root, BETA), 2),
        ]
    );

    // An edited template counts without its registration being indexed again.
    let alpha = template_path(root, ALPHA);
    index.index(&parsed(&alpha, &overriding("alpha"))).unwrap();
    assert_eq!(
        titles(&lenses_for(&provider, &template_path(root, CORE), CARD)),
        ["Overridden by Alpha (without parent()) and Beta"]
    );
    // So does one that is open and not saved yet.
    let document = swlsp_lsp::TextDocument::new(p(&alpha), "{% block other %}{% endblock %}", 1);
    index.update_live_document(
        &p(&alpha),
        document.root().as_ref(),
        document.source(),
        Some(document.line_index()),
    );
    assert_eq!(
        titles(&lenses_for(&provider, &template_path(root, CORE), CARD)),
        [
            "Overridden by Beta",
            "Overridden by Alpha (without parent())"
        ]
    );
}

#[test]
fn block_lens_covers_vue_overrides() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let components = Arc::new(AdminComponentIndexer::new(&p(&root.join("cache")), None).unwrap());
    let file =
        |package: &str, name: &str| root.join(package).join(ADMIN).join("sw-card").join(name);
    let native = |body: &str| {
        format!("<template>\n<sw-block extends=\"buy\">{body}</sw-block>\n</template>")
    };
    let register = "import template from './sw-card.html.twig';\nShopware.Component.register('sw-card', { template });";
    let mine = native("<sw-block-parent />");
    let sources = [
        (file(CORE, "sw-card.html.twig"), CARD.to_owned()),
        (file(CORE, "index.js"), register.to_owned()),
        (file(MINE, "sw-card.override.vue"), mine.clone()),
        (file(ALPHA, "index.override.vue"), native("alpha")),
        (file(BETA, "sw-card.html.twig"), overriding("{% parent %}")),
        (
            file(BETA, "index.js"),
            register.replace("register", "override"),
        ),
    ];
    for (path, source) in &sources {
        write(path, source);
        components.index(&parsed(path, source)).unwrap();
    }
    let provider = AdminBlockCollisionCodeLensProvider::new(components.clone(), None);

    let lenses = lenses_for(&provider, &file(MINE, "sw-card.override.vue"), &mine);
    assert_eq!(
        titles(&lenses),
        ["Also overridden by Alpha (without parent()) and Beta"]
    );
    assert_eq!(lenses[0].range.start.line, 1);
    assert_eq!(
        targets(&lenses[0]),
        [
            target(&file(ALPHA, "index.override.vue"), 2),
            target(&file(BETA, "sw-card.html.twig"), 2),
        ]
    );

    // Core and Twig overrides see them too, with unsaved changes.
    let alpha = file(ALPHA, "index.override.vue");
    let edited = parsed(&alpha, &native("<sw-block-parent />"));
    components.update_live_document(
        &p(&alpha),
        Some(&edited.syntax_tree().unwrap().root()),
        edited.source(),
        None,
    );
    let core = lenses_for(&provider, &file(CORE, "sw-card.html.twig"), CARD);
    assert_eq!(titles(&core), ["Overridden by Alpha, Beta and Mine"]);
}

#[test]
fn block_lens_covers_the_blocks_of_a_vue_component() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let components = Arc::new(AdminComponentIndexer::new(&p(&root.join("cache")), None).unwrap());
    let file = |package: &str, name: &str| root.join(package).join(ADMIN).join(name);
    let base = "<template>\n<div><sw-block name=\"buy\"><p /></sw-block></div>\n</template>";
    let sources = [
        (file(CORE, "sw-card.vue"), base),
        (
            file(CORE, "main.js"),
            "Shopware.Component.register('sw-card', () => import('./sw-card.vue'));",
        ),
        (
            file(MINE, "sw-card.override.vue"),
            "<template><sw-block extends=\"buy\" /></template>",
        ),
        // The same block name in another component is another block.
        (
            file(BETA, "sw-other.override.vue"),
            "<template><sw-block extends=\"buy\" /></template>",
        ),
    ];
    for (path, source) in &sources {
        write(path, source);
        components.index(&parsed(path, source)).unwrap();
    }
    let provider = AdminBlockCollisionCodeLensProvider::new(components, None);
    let lenses = lenses_for(&provider, &file(CORE, "sw-card.vue"), base);
    assert_eq!(titles(&lenses), ["Overridden by Mine (without parent())"]);
}

// -- member collisions --

/// Indexes one script per source root and returns the collision lenses of the
/// first one.
fn script_lenses(
    root: &std::path::Path,
    scripts: &[(&str, &str, &str)],
) -> Vec<swlsp_lsp_protocol::CodeLens> {
    let components = Arc::new(AdminComponentIndexer::new(&p(&root.join("cache")), None).unwrap());
    for (package, file, script) in scripts {
        let path = root.join(package).join(ADMIN).join(file);
        write(&path, script);
        components.index(&parsed(&path, script)).unwrap();
    }
    let (package, file, script) = scripts[0];
    lenses_for(
        &AdminMemberCollisionCodeLensProvider::new(components, None),
        &root.join(package).join(ADMIN).join(file),
        script,
    )
}

/// The line and title of every lens.
fn placed(lenses: &[swlsp_lsp_protocol::CodeLens]) -> Vec<(u32, String)> {
    lenses
        .iter()
        .map(|lens| lens.range.start.line)
        .zip(titles(lenses))
        .collect()
}

const CARD_JS: &str = "Shopware.Component.register('sw-card', {
    data() {
        return { isLoading: false };
    },
    computed: {
        title() { return ''; },
    },
    methods: {
        save() {},
        load() {},
    },
});";

const MINE_JS: &str = "Shopware.Component.override('sw-card', {
    inject: ['repositoryFactory'],
    data() {
        return { config: null };
    },
    created() {},
    methods: {
        save() { return this.$super('save'); },
        load() { this.$super('save'); },
        mine() {},
    },
});";

const ALPHA_JS: &str = "Shopware.Component.override('sw-card', {
    inject: ['repositoryFactory'],
    computed: {
        config() { return 1; },
        title: {
            get() { return this.$super('title.get'); },
            set(value) {},
        },
    },
    created() {},
    methods: {
        save() { /* this.$super('save') */ },
        load: async function () { await this.$super('load'); },
    },
});";

#[test]
fn member_lens_names_the_other_extensions_defining_it() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let lenses = script_lenses(
        root,
        &[
            (MINE, "index.js", MINE_JS),
            (CORE, "index.js", CARD_JS),
            (ALPHA, "index.js", ALPHA_JS),
            // Another file of the same extension is no collision.
            (MINE, "other.js", MINE_JS),
        ],
    );
    assert_eq!(
        placed(&lenses),
        [
            (0, "Also overridden by Alpha".to_owned()),
            (3, "Also defined by Alpha (without $super)".to_owned()),
            (7, "Also defined by Alpha (without $super)".to_owned()),
            (8, "Also defined by Alpha, no $super here".to_owned()),
        ]
    );
    let alpha = root.join(ALPHA).join(ADMIN).join("index.js");
    assert_eq!(targets(&lenses[0]), [target(&alpha, 1)]);
    assert_eq!(targets(&lenses[1]), [target(&alpha, 4)]);
    assert_eq!(targets(&lenses[2]), [target(&alpha, 12)]);
}

#[test]
fn member_lens_names_the_overrides_of_the_original() {
    let root = tempfile::tempdir().unwrap();
    let lenses = script_lenses(
        root.path(),
        &[
            (CORE, "index.js", CARD_JS),
            (ALPHA, "index.js", ALPHA_JS),
            // A component of its own changes nothing in the one it extends.
            (
                BETA,
                "index.js",
                "Shopware.Component.extend('beta-card', 'sw-card', { methods: { load() {} } });",
            ),
        ],
    );
    assert_eq!(
        placed(&lenses),
        [
            (5, "Overridden by Alpha".to_owned()),
            (8, "Overridden by Alpha (without $super)".to_owned()),
            (9, "Overridden by Alpha".to_owned()),
        ]
    );
}

#[test]
fn member_lens_follows_imported_configurations() {
    let root = tempfile::tempdir().unwrap();
    let lenses = script_lenses(
        root.path(),
        &[
            (
                MINE,
                "sw-card/index.js",
                "export default {\n    methods: {\n        save() {},\n    },\n};",
            ),
            (
                MINE,
                "main.js",
                "Shopware.Component.override('sw-card', () => import('./sw-card'));",
            ),
            (
                ALPHA,
                "index.ts",
                "const config = { methods: { save } };\nShopware.Component.override('sw-card', config);",
            ),
            (
                BETA,
                "sw-card.override.vue",
                "<template><sw-block extends=\"buy\" /></template>",
            ),
        ],
    );
    // It is not known what the imported function of Alpha calls.
    assert_eq!(
        placed(&lenses),
        [
            (0, "Also overridden by Alpha and Beta".to_owned()),
            (2, "Also defined by Alpha, no $super here".to_owned()),
        ]
    );
}

#[test]
fn member_lens_follows_unsaved_changes() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let components = Arc::new(AdminComponentIndexer::new(&p(&root.join("cache")), None).unwrap());
    let path = |package: &str| root.join(package).join(ADMIN).join("index.js");
    let script = |method: &str| {
        format!("Shopware.Component.override('sw-card', {{ methods: {{ {method}() {{}} }} }});")
    };
    for (package, method) in [(MINE, "save"), (ALPHA, "load")] {
        write(&path(package), &script(method));
        components
            .index(&parsed(&path(package), &script(method)))
            .unwrap();
    }
    let provider = AdminMemberCollisionCodeLensProvider::new(components.clone(), None);
    assert_eq!(
        titles(&lenses_for(&provider, &path(MINE), &script("save"))),
        ["Also overridden by Alpha"]
    );
    let document = swlsp_lsp::TextDocument::new(p(&path(MINE)), &script("load"), 2);
    components.update_live_document(
        &p(&path(MINE)),
        document.root().as_ref(),
        document.source(),
        Some(document.line_index()),
    );
    assert_eq!(
        titles(&lenses_for(&provider, &path(MINE), &script("load"))),
        [
            "Also overridden by Alpha",
            "Also defined by Alpha (without $super), no $super here"
        ]
    );
}
