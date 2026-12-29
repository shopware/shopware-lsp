use super::live_legacy_test::update_live;
use super::support::*;
use crate::*;

/// A Meteor component wrapped under its own name, as Shopware does it, and a
/// second wrapper around that one.
fn index_attrs_wrappers(indexer: &AdminComponentIndexer, root: &std::path::Path) -> [String; 4] {
    let path = |path: &str| path_string(root, path);
    let admin = "src/Administration/Resources/app/administration";
    let meteor = path(&format!(
        "{admin}/node_modules/@shopware-ag/meteor-component-library/dist/esm/MtCard.d.ts"
    ));
    index_source(
        indexer,
        &meteor,
        "type __VLS_Props = {
    title: string;
    /** @deprecated */
    large?: boolean;
    inheritance?: boolean;
    positionIdentifier?: number;
};
declare const __VLS_component: import(\"vue\").DefineComponent<__VLS_Props, {}, {}, {}, {}, {}, {}, {
    \"update:inheritance\": (value: boolean) => any;
}, string, {}, Readonly<__VLS_Props> & Readonly<{
    \"onUpdate:inheritance\"?: ((value: boolean) => any) | undefined;
}>, {}, {}, {}, {}, string, {}, false, {}, any>;
declare function __VLS_template(): {
    attrs: Partial<{}>;
    slots: {
        toolbar?(_: {}): any;
        default?(_: {}): any;
    };
};
",
    );
    let wrapper = path(&format!(
        "{admin}/src/app/component/meteor-wrapper/mt-card/index.ts"
    ));
    write_file(
        std::path::Path::new(&wrapper.replace("index.ts", "mt-card.html.twig")),
        r#"<mt-card-original v-bind="$attrs" :large="true">
    <template v-for="(_, name) in $slots" #[name]="data"><slot :name="name" v-bind="data"></slot></template>
</mt-card-original>"#,
    );
    index_source(
        indexer,
        &wrapper,
        "import MtCard from '@shopware-ag/meteor-component-library/dist/esm/MtCard';
import template from './mt-card.html.twig';
export default Shopware.Component.wrapComponentConfig({
    template,
    components: { 'mt-card-original': MtCard },
    inheritAttrs: false,
    props: { positionIdentifier: { type: String, required: true } },
});
",
    );
    let outer = path(&format!("{admin}/src/app/component/acme-card/index.js"));
    write_file(
        std::path::Path::new(&outer.replace("index.js", "acme-card.html.twig")),
        r#"<acme-card v-if="nested" v-bind="{ ...$attrs }" /><mt-card v-else v-bind="$attrs" />"#,
    );
    index_source(
        indexer,
        &outer,
        "import template from './acme-card.html.twig';
Shopware.Component.register('acme-card', { template, props: { nested: Boolean } });
",
    );
    [
        meteor,
        wrapper.clone(),
        wrapper.replace("index.ts", "mt-card.html.twig"),
        outer,
    ]
}

#[test]
fn wrappers_offer_what_they_pass_on() {
    let dir = temp_dir();
    let indexer = new_indexer(dir.path());
    let [meteor, wrapper, template, _] = index_attrs_wrappers(&indexer, dir.path());
    let tag = |template: &str, name: &str| {
        indexer
            .get_component_for_template_tag(template, name, None)
            .unwrap()
            .expect("component")
    };
    let props = |component: &VueComponent| {
        component
            .props
            .iter()
            .map(|prop| (prop.name.clone(), prop.required))
            .collect::<Vec<_>>()
    };

    let card = tag("", "mt-card");
    assert_eq!(
        props(&card),
        [
            ("positionIdentifier".to_owned(), true),
            ("title".to_owned(), false),
            ("inheritance".to_owned(), false),
        ]
    );
    assert_eq!(
        card.component_prop("positionIdentifier").unwrap().type_,
        "String"
    );
    assert_eq!(card.component_prop("title").unwrap().file_path, meteor);
    assert_eq!(
        card.component_prop("positionIdentifier").unwrap().file_path,
        wrapper
    );
    assert!(card.component_event("update:inheritance").is_some());
    assert!(card.component_slot("toolbar").is_some());

    // The wrapped component is the one of Meteor, not the wrapper itself.
    let original = tag(&template, "mt-card-original");
    assert_eq!(
        original.component_prop("positionIdentifier").unwrap().type_,
        "number"
    );
    assert!(original.component_prop("large").is_some());

    // Wrappers can be nested, or contain themselves.
    let outer = tag("", "acme-card");
    assert_eq!(
        props(&outer),
        [
            ("nested".to_owned(), false),
            ("positionIdentifier".to_owned(), false),
            ("title".to_owned(), false),
            ("inheritance".to_owned(), false),
        ]
    );
    assert!(outer.component_event("update:inheritance").is_some());
    assert!(outer.component_slot("toolbar").is_none());

    // The code of the wrapper has no access to them.
    let own = indexer.get_effective_component("mt-card").unwrap().unwrap();
    assert_eq!(own.props.len(), 1);
    assert!(own.template_member("title").is_none());

    let exposing = indexer
        .get_components_exposing_symbol(&AdminSymbolTarget {
            kind: AdminSymbolKind::ComponentProp,
            owner: meteor,
            name: "title".into(),
        })
        .unwrap();
    let names: Vec<_> = exposing.iter().map(|component| &component.name).collect();
    assert_eq!(names, ["acme-card", "mt-card"]);
}

#[test]
fn wrappers_follow_the_open_template() {
    let dir = temp_dir();
    let indexer = new_indexer(dir.path());
    let [_, _, template, _] = index_attrs_wrappers(&indexer, dir.path());
    let title = || {
        indexer
            .get_component_for_template_tag("", "mt-card", None)
            .unwrap()
            .unwrap()
            .component_prop("title")
            .cloned()
    };
    assert!(title().is_some());
    for (source, offered) in [
        (r#"<mt-card-original :title="own" />"#, false),
        (r#"<mt-card-original v-bind="$attrs" />"#, true),
        (r#"<mt-card-original v-bind="$attrs" title="Own" />"#, false),
    ] {
        update_live(&indexer, &template, source);
        assert_eq!(title().is_some(), offered, "{source}");
    }
    indexer.remove_live_document(&template);
    assert!(title().is_some());
}

#[test]
fn wrappers_accept_what_any_wrapped_component_accepts() {
    let dir = temp_dir();
    let indexer = new_indexer(dir.path());
    let admin = "src/Administration/Resources/app/administration/src/app/component";
    let register = |name: &str, template: &str, props: &str| {
        let path = path_string(dir.path(), &format!("{admin}/{name}/index.js"));
        write_file(
            std::path::Path::new(&path.replace("index.js", &format!("{name}.html.twig"))),
            template,
        );
        index_source(
            &indexer,
            &path,
            &format!(
                "import template from './{name}.html.twig';
Shopware.Component.register('{name}', {{ template, props: {{ {props} }} }});
"
            ),
        );
    };
    let variant = |values: &str| {
        format!(
            "type: String, required: true, validValues: [{values}], validator(value) {{ return [{values}].includes(value); }}"
        )
    };
    register(
        "sw-new",
        "<div></div>",
        &format!(
            "variant: {{ {} }}, look: {{ {} }}, size: String",
            variant("'a', 'b'"),
            variant("'a', 'b'")
        ),
    );
    register(
        "sw-old",
        "<div></div>",
        &format!(
            "variant: {{ {} }}, look: {{ {} }}, size: {{ type: [Number, String] }}",
            variant("'b', 'c'"),
            variant("'b', 'c'")
        ),
    );
    register(
        "sw-both",
        r#"<sw-new v-if="!old" v-bind="$attrs" look="a" /><sw-old v-else v-bind="$attrs" />"#,
        "old: Boolean",
    );
    let both = indexer
        .get_component_for_template_tag("", "sw-both", None)
        .unwrap()
        .unwrap();
    let prop = |name: &str| both.component_prop(name).expect("prop");
    assert_eq!(prop("variant").allowed_values, ["a", "b", "c"]);
    assert!(prop("variant").allowed_values_complete);
    assert!(!prop("variant").required);
    // `sw-new` ignores what is passed as `look`.
    assert_eq!(prop("look").allowed_values, ["b", "c"]);
    assert!(!prop("look").allowed_values_complete);
    assert_eq!(prop("size").type_, "String | Number");
}
