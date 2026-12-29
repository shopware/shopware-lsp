use crate::config::{ConfigError, parse};
use crate::resolve::{Input, Module, Problem};
use crate::{Entity, EntityField, GeneratedFile, Kind, Style, render, resolve};

fn field(name: &str, kind: Kind) -> EntityField {
    EntityField {
        name: name.to_owned(),
        kind,
        ..EntityField::default()
    }
}

fn review() -> Entity {
    Entity {
        name: "acme_review".to_owned(),
        fields: vec![
            field("id", Kind::Other),
            EntityField {
                required: true,
                translated: true,
                ..field("title", Kind::String)
            },
            EntityField {
                allow_html: true,
                translated: true,
                ..field("text", Kind::LongText)
            },
            field("rating", Kind::Int),
            field("active", Kind::Bool),
            EntityField {
                choices: vec!["open".to_owned(), "done".to_owned()],
                ..field("status", Kind::String)
            },
            field("productId", Kind::Other),
            EntityField {
                foreign_key: "productId".to_owned(),
                target_entity: "product".to_owned(),
                target_label: "name".to_owned(),
                ..field("product", Kind::ManyToOne)
            },
            EntityField {
                read_only: true,
                ..field("score", Kind::Float)
            },
            field("publishedAt", Kind::DateTime),
            field("createdAt", Kind::Timestamp),
            field("updatedAt", Kind::Timestamp),
        ],
    }
}

/// The review with associations of every kind.
fn related() -> Entity {
    let mut entity = review();
    let to_one = |name: &str, target: &str, label: &str| EntityField {
        foreign_key: format!("{name}Id"),
        target_entity: target.to_owned(),
        target_label: label.to_owned(),
        ..field(name, Kind::ManyToOne)
    };
    let to_many = |name: &str, target: &str| EntityField {
        target_entity: target.to_owned(),
        target_label: "name".to_owned(),
        mapping_entity: format!("acme_review_{target}"),
        ..field(name, Kind::ManyToMany)
    };
    entity.fields.extend([
        to_one("category", "acme_category", "name"),
        to_one("cover", "media", "fileName"),
        to_many("tags", "tag"),
        to_many("products", "product"),
        to_many("categories", "category"),
        EntityField {
            target_entity: "acme_comment".to_owned(),
            ..field("comments", Kind::OneToMany)
        },
    ]);
    entity
}

fn rendered(source: &str, style: Style) -> Vec<GeneratedFile> {
    rendered_for(source, &review(), style)
}

fn rendered_for(source: &str, entity: &Entity, style: Style) -> Vec<GeneratedFile> {
    let (module, problems) = resolved_for(source, entity);
    assert_eq!(problems, [], "problems");
    render(&module, style)
}

const FULL: &str = r##"
version: 1
modules:
  acme-review:
    entity: acme_review
    title: { en-GB: Reviews, de-DE: Bewertungen }
    icon: regular-star
    color: "#ff68b4"
    labelField: title
    navigation: { parent: sw-catalogue, position: 50 }
    locales: { en-GB: {}, de-DE: {}, fr-FR: {} }
    listing:
      limit: 50
      sorting: { field: rating, direction: DESC }
      columns:
        rating: { position: 5, inlineEdit: true, label: { de-DE: Sterne } }
        createdAt: { enable: false }
        status: { sortable: false, align: center }
    detail:
      cards:
        general:
          title: { en-GB: Basics }
          fields:
            rating:
              position: 1
              required: true
              helpText: { en-GB: One to five }
              component: { type: number, props: { min: 1, max: 5, step: 1, fillDigits: true, suffix: stars } }
            score: { enable: false }
        content:
          position: 20
          fields:
            text: { component: { type: textarea }, placeholder: { en-GB: Write } }
            status:
              component:
                type: select
                options:
                  open: { label: { en-GB: Open, de-DE: Offen } }
                  closed: { position: 1 }
            product: { component: { type: entity-select, labelProperty: productNumber } }
            active: { component: { type: custom, name: acme-toggle } }
"##;

/// Every generated file is read without a syntax error by the parser of
/// its language.
#[test]
fn generated_files_have_no_syntax_errors() {
    let parsers: [fn(&str) -> _; 4] = [
        swlsp_parser_js::parse,
        swlsp_parser_json::parse,
        swlsp_parser_scss::parse,
        swlsp_parser_twig::parse,
    ];
    std::hint::black_box(parsers);
    let minimal = "modules:\n  acme-review:\n    entity: acme_review\n";
    let unmanaged = "modules:\n  acme-review:\n    entity: acme_review\n    acl: { enable: false }\n    navigation: { enable: false }\n    listing: { managed: false }\n    detail: { managed: false }\n";
    for (source, entity) in [
        (minimal, review()),
        (minimal, related()),
        (ASSOCIATIONS, related()),
        (FULL, review()),
        (unmanaged, related()),
    ] {
        for style in [Style::Meteor, Style::Classic] {
            for file in rendered_for(source, &entity, style) {
                let parse = swlsp_language::LanguageId::from_path(&file.path)
                    .and_then(|language| language.parse(&file.content))
                    .unwrap_or_else(|| panic!("no parser for {}", file.path));
                let errors: Vec<String> = parse
                    .errors
                    .iter()
                    .map(|error| error.message().to_owned())
                    .collect();
                assert_eq!(
                    errors,
                    Vec::<String>::new(),
                    "{}\n{}",
                    file.path,
                    file.content
                );
                assert!(file.content.ends_with('\n') && !file.content.ends_with("\n\n"));
                assert!(
                    !file.content.lines().any(|line| line.ends_with(' ')),
                    "{}",
                    file.path
                );
            }
        }
    }
}

fn resolved_for(source: &str, entity: &Entity) -> (Module, Vec<Problem>) {
    let config = parse(source).unwrap();
    let (name, module) = config.modules.iter().next().unwrap();
    resolve(name, module, entity, config.version)
}

fn resolved(source: &str) -> (Module, Vec<Problem>) {
    resolved_for(source, &review())
}

fn content(files: &[GeneratedFile], path: &str) -> String {
    files
        .iter()
        .find(|file| file.path == path)
        .unwrap_or_else(|| panic!("no file {path}"))
        .content
        .clone()
}

#[test]
fn a_module_is_derived_from_its_entity() {
    let (module, problems) = resolved("modules:\n  acme-review:\n    entity: acme_review\n");
    assert_eq!(problems, []);
    assert_eq!(module.label_field.as_deref(), Some("title"));
    assert!(module.translated);
    assert_eq!(module.locales, ["de-DE", "en-GB"]);
    assert_eq!(module.title["en-GB"], "Acme review");
    // Scalar fields are columns; long texts, associations and what the
    // server writes are not. The label field links to the record.
    let columns: Vec<(&str, bool)> = module
        .listing
        .columns
        .iter()
        .map(|column| (column.property.as_str(), column.primary))
        .collect();
    assert_eq!(
        columns,
        [
            ("title", true),
            ("rating", false),
            ("active", false),
            ("status", false),
            ("publishedAt", false),
            ("createdAt", false),
        ]
    );
    assert_eq!(
        (module.listing.sort_by.as_str(), module.listing.descending),
        ("createdAt", true)
    );
    // One card with every field a form has an input for; the association
    // stands for its foreign key.
    let [card] = module.detail.cards.as_slice() else {
        panic!("{:?}", module.detail.cards);
    };
    let fields: Vec<(&str, &str)> = card
        .fields
        .iter()
        .map(|field| (field.name.as_str(), field.model.as_str()))
        .collect();
    assert_eq!(
        fields,
        [
            ("title", "title"),
            ("text", "text"),
            ("rating", "rating"),
            ("active", "active"),
            ("status", "status"),
            ("product", "productId"),
            ("publishedAt", "publishedAt"),
        ]
    );
    assert_eq!(card.fields[1].input, Input::TextEditor);
    assert!(card.fields[0].required && card.fields[0].translated);
    let acl = module.acl.unwrap();
    assert_eq!(acl.parent, None);
    // A select of products tells variants apart by their options.
    assert_eq!(
        acl.read,
        ["product", "property_group", "property_group_option"]
    );
}

#[test]
fn the_description_overrides_what_is_derived() {
    let (module, problems) = resolved(FULL);
    assert_eq!(problems, []);
    assert_eq!(module.locales, ["de-DE", "en-GB", "fr-FR"]);
    // A locale without a text takes the one of the main locale.
    assert_eq!(module.title["fr-FR"], "Reviews");
    let columns: Vec<&str> = module
        .listing
        .columns
        .iter()
        .map(|column| column.property.as_str())
        .collect();
    assert_eq!(
        columns,
        ["rating", "title", "active", "status", "publishedAt"]
    );
    assert_eq!(module.listing.columns[0].inline_edit, Some("number"));
    assert_eq!(module.listing.columns[0].label["de-DE"], "Sterne");
    assert_eq!(module.listing.columns[0].label["en-GB"], "Rating");
    let cards: Vec<(&str, Vec<&str>)> = module
        .detail
        .cards
        .iter()
        .map(|card| {
            (
                card.name.as_str(),
                card.fields
                    .iter()
                    .map(|field| field.name.as_str())
                    .collect(),
            )
        })
        .collect();
    // A field named in a card leaves the default one.
    assert_eq!(
        cards,
        [
            ("general", vec!["rating", "title", "publishedAt"]),
            ("content", vec!["text", "active", "status", "product"]),
        ]
    );
    assert_eq!(module.acl.unwrap().parent.as_deref(), Some("catalogues"));
    assert_eq!(module.navigation.unwrap().position, 50);
}

#[test]
fn without_auto_only_what_is_named_is_generated() {
    let (module, problems) = resolved(
        "modules:\n  acme-review:\n    entity: acme_review\n    listing:\n      auto: false\n      columns: { rating: {} }\n    detail:\n      auto: false\n      cards: { main: { fields: { title: {} } } }\n",
    );
    assert_eq!(problems, []);
    assert_eq!(module.listing.columns.len(), 1);
    let cards: Vec<&str> = module
        .detail
        .cards
        .iter()
        .map(|card| card.name.as_str())
        .collect();
    assert_eq!(cards, ["main"]);
}

#[test]
fn what_does_not_fit_the_entity_is_a_problem() {
    let (_, problems) = resolved(
        "modules:\n  Review:\n    entity: acme_review\n    labelField: nope\n    listing:\n      sorting: { field: nope }\n      columns:\n        text: { inlineEdit: true }\n    detail:\n      cards:\n        a-b: {}\n        one: { fields: { title: {}, score: {}, status: { component: { type: select, options: {} } } } }\n        two: { fields: { title: {} } }\n",
    );
    let found: Vec<(String, &str)> = problems
        .iter()
        .map(|problem| (problem.path[2..].join("."), problem.message.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            (
                String::new(),
                "Module name \"Review\" must be lower-case words joined by dashes, with a prefix: \"acme-review\""
            ),
            (
                "detail.cards.a-b".to_owned(),
                "Card name \"a-b\" may hold letters, digits and underscores only"
            ),
            (
                "labelField".to_owned(),
                "Entity \"acme_review\" has no field \"nope\""
            ),
            (
                "listing.columns.text.inlineEdit".to_owned(),
                "Field \"text\" cannot be edited in a list"
            ),
            (
                "listing.sorting.field".to_owned(),
                "Entity \"acme_review\" has no field \"nope\""
            ),
            (
                "detail.cards.two.fields.title".to_owned(),
                "Field \"title\" is in card \"one\" already"
            ),
            (
                "detail.cards.one.fields.score".to_owned(),
                "Field \"score\" has no input a form can be generated with; name one with \"component\""
            ),
        ]
    );
}

#[test]
fn the_format_refuses_what_it_does_not_know() {
    // A file that does not parse describes nothing, not "no modules".
    assert!(parse("modules: {\"acme-review\":{\"entity\":\"acme_review\"}}\n}").is_err());
    assert_eq!(parse("").unwrap().version, 2);
    assert_eq!(parse("version: 1\n").unwrap().version, 1);
    assert_eq!(
        parse("version: 3\n"),
        Err(ConfigError::Version { found: 3 })
    );
    for source in [
        "modules: { acme-review: { entity: a, unknown: 1 } }",
        "modules: { acme-review: { listing: { columns: [title] } } }",
        "modules: { acme-review: { detail: { cards: { c: { fields: { f: { component: { type: slider } } } } } } } }",
        "modules: { acme-review: { detail: { cards: { c: { fields: { f: { component: { type: text, rows: 2 } } } } } } } }",
    ] {
        assert!(
            matches!(parse(source), Err(ConfigError::Decode { .. })),
            "{source}"
        );
    }
}

#[test]
fn the_pages_follow_the_style_and_the_roles() {
    let minimal = "modules:\n  acme-review:\n    entity: acme_review\n";
    let meteor = rendered(minimal, Style::Meteor);
    let classic = rendered(minimal, Style::Classic);
    let detail = "generated/page/acme-review-detail/acme-review-detail.html.twig";
    assert!(
        content(&meteor, detail)
            .contains("<mt-text-field\n                        v-model=\"item.title\"")
    );
    assert!(
        content(&classic, detail)
            .contains("<sw-text-field\n                        v-model:value=\"item.title\"")
    );
    let script = "generated/page/acme-review-detail/index.js";
    assert!(
        content(&meteor, script)
            .contains("Shopware.Store.get('context').resetLanguageToDefault();")
    );
    assert!(
        content(&classic, script)
            .contains("Shopware.State.commit('context/resetLanguageToDefault');")
    );
    // Every field sits in a block named after its card and itself.
    assert!(
        content(&meteor, detail)
            .contains("{% block acme_review_detail_card_general_field_published_at %}")
    );

    // Without roles nothing asks the access control, and no file declares
    // them; a page taken over lies outside the generated directory.
    let open = rendered(
        "modules:\n  acme-review:\n    entity: acme_review\n    acl: { enable: false }\n    listing: { managed: false }\n",
        Style::Meteor,
    );
    let paths: Vec<(&str, bool)> = open
        .iter()
        .map(|file| (file.path.as_str(), file.once))
        .collect();
    assert_eq!(
        paths,
        [
            ("generated/index.js", false),
            (
                "generated/page/acme-review-detail/acme-review-detail.html.twig",
                false
            ),
            ("generated/page/acme-review-detail/index.js", false),
            ("generated/snippet/de-DE.json", false),
            ("generated/snippet/en-GB.json", false),
            ("page/acme-review-list/acme-review-list.html.twig", true),
            ("page/acme-review-list/index.js", true),
        ]
    );
    assert!(open.iter().all(|file| !file.content.contains("acl")), "acl");
    assert!(content(&open, "generated/index.js").contains("import('../page/acme-review-list')"));
}

#[test]
fn snippets_hold_every_text_in_sorted_order() {
    let files = rendered(FULL, Style::Meteor);
    let german: serde_json::Value =
        serde_json::from_str(&content(&files, "generated/snippet/de-DE.json")).unwrap();
    let module = &german["acme-review"];
    assert_eq!(module["general"]["title"], "Bewertungen");
    assert_eq!(module["list"]["columns"]["rating"], "Sterne");
    assert_eq!(module["list"]["buttonCreate"], "Hinzufügen");
    assert_eq!(module["detail"]["cards"]["general"]["title"], "Basics");
    assert_eq!(
        module["detail"]["fields"]["rating"]["helpText"],
        "One to five"
    );
    assert_eq!(
        module["detail"]["fields"]["status"]["options"]["open"],
        "Offen"
    );
    assert_eq!(
        module["detail"]["fields"]["status"]["options"]["closed"],
        "Closed"
    );
    assert_eq!(
        german["sw-privileges"]["permissions"]["acme_review"]["label"],
        "Bewertungen"
    );
    let english = content(&files, "generated/snippet/en-GB.json");
    assert!(english.find("\"detail\"").unwrap() < english.find("\"general\"").unwrap());
}

#[test]
fn cells_show_booleans_and_times_readably() {
    let source = "modules:\n  acme-review:\n    entity: acme_review\n";
    for (style, icon) in [(Style::Meteor, "<mt-icon"), (Style::Classic, "<sw-icon")] {
        let list = content(
            &rendered(source, style),
            "generated/page/acme-review-list/acme-review-list.html.twig",
        );
        for expected in [
            "{% block acme_review_list_grid_columns_active %}",
            "#column-active=\"{ item }\"",
            icon,
            "{% block acme_review_list_grid_columns_published_at %}",
            "#column-publishedAt=\"{ item }\"",
            ":date=\"item.publishedAt\"",
        ] {
            assert!(list.contains(expected), "{expected} in {list}");
        }
        assert!(!list.contains("#column-title"), "{list}");
    }
    // The search bar of the list names the entity.
    let snippets = content(
        &rendered(source, Style::Meteor),
        "generated/snippet/en-GB.json",
    );
    let snippets: serde_json::Value = serde_json::from_str(&snippets).unwrap();
    assert_eq!(
        snippets["global"]["entities"]["acme_review"],
        snippets["acme-review"]["general"]["title"]
    );
}

const ASSOCIATIONS: &str = r#"
modules:
  acme-review:
    entity: acme_review
    listing:
      sorting: { field: category }
      columns: { category: {}, tags: {} }
    detail:
      cards:
        more:
          fields:
            category: { component: { type: custom, name: acme-tree, model: value } }
            comments: { component: { type: custom, name: acme-comments } }
"#;

#[test]
fn associations_are_edited_with_an_input_of_their_own() {
    let minimal = "modules:\n  acme-review:\n    entity: acme_review\n";
    let (module, problems) = resolved_for(minimal, &related());
    assert_eq!(problems, []);
    // A list of comments has no input: the caller is told.
    assert_eq!(module.left_out, ["comments"]);
    let files = rendered_for(minimal, &related(), Style::Meteor);
    let page = content(
        &files,
        "generated/page/acme-review-detail/acme-review-detail.html.twig",
    );
    for expected in [
        "<sw-media-field\n                        v-model:value=\"item.coverId\"",
        "<sw-entity-tag-select\n                        v-model:entity-collection=\"item.tags\"",
        "<sw-entity-multi-select\n                        v-model:entity-collection=\"item.products\"\n                        label-property=\"name\"\n                        display-variants\n                        :context=\"productContext\"\n                        :criteria=\"productCriteria\"",
        "<sw-entity-multi-select\n                        v-model:entity-collection=\"item.categories\"",
    ] {
        assert!(page.contains(expected), "{expected} in {page}");
    }
    let script = content(&files, "generated/page/acme-review-detail/index.js");
    // What is not loaded would look empty and be saved as such.
    for expected in [
        "criteria.addAssociation('tags');",
        "criteria.addAssociation('products.options.group');",
        "criteria.addAssociation('categories');",
        ".get(this.entityId, this.productContext, this.getDetailCriteria())",
    ] {
        assert!(script.contains(expected), "{expected} in {script}");
    }
    let acl = content(&files, "generated/acl.js");
    for expected in [
        "'tag:read',",
        "'acme_category:read',",
        "getPrivileges('media.viewer'),",
        "'acme_review:update',",
        "'acme_review_tag:create',",
        "'acme_review_product:delete',",
        "'tag:create',",
        "getPrivileges('media.creator'),",
    ] {
        assert!(acl.contains(expected), "{expected} in {acl}");
    }
}

#[test]
fn version_1_derives_what_it_always_derived() {
    let source = "version: 1\nmodules:\n  acme-review:\n    entity: acme_review\n";
    let (module, _) = resolved_for(source, &related());
    let inputs: Vec<(&str, &Input)> = module.detail.cards[0]
        .fields
        .iter()
        .map(|field| (field.name.as_str(), &field.input))
        .collect();
    assert_eq!(inputs.last().unwrap().0, "cover");
    assert!(matches!(
        inputs.last().unwrap().1,
        Input::EntitySelect { .. }
    ));
    assert_eq!(
        module.left_out,
        ["tags", "products", "categories", "comments"]
    );
}

#[test]
fn a_list_shows_the_names_of_associated_records() {
    let files = rendered_for(ASSOCIATIONS, &related(), Style::Meteor);
    let script = content(&files, "generated/page/acme-review-list/index.js");
    for expected in [
        "property: 'category.name'",
        "sortBy: 'category.name'",
        "criteria.addAssociation('category');",
        "criteria.addAssociation('tags');",
        "label: 'acme-review.list.columns.category'",
    ] {
        assert!(script.contains(expected), "{expected} in {script}");
    }
    let page = content(
        &files,
        "generated/page/acme-review-list/acme-review-list.html.twig",
    );
    assert!(page.contains("(item.tags || []).map("), "{page}");
    // A component of the plugin gets the id of a to-one association, and
    // the loaded records of a to-many one.
    let detail = content(
        &files,
        "generated/page/acme-review-detail/acme-review-detail.html.twig",
    );
    assert!(
        detail.contains("v-model:value=\"item.categoryId\""),
        "{detail}"
    );
    assert!(detail.contains("v-model=\"item.comments\""), "{detail}");
    assert!(
        content(&files, "generated/page/acme-review-detail/index.js")
            .contains("addAssociation('comments')")
    );
}

#[test]
fn an_input_that_cannot_edit_an_association_is_a_problem() {
    let (_, problems) = resolved_for(
        "modules:\n  acme-review:\n    entity: acme_review\n    listing: { columns: { comments: {} } }\n    detail:\n      cards:\n        one:\n          fields:\n            tags: { component: { type: text } }\n            comments: { component: { type: entity-select } }\n            cover: { helpText: { en-GB: Large } }\n",
        &related(),
    );
    let paths: Vec<String> = problems
        .iter()
        .map(|problem| problem.path[2..].join("."))
        .collect();
    assert_eq!(
        paths,
        [
            "listing.columns.comments",
            "detail.cards.one.fields.cover.helpText",
            "detail.cards.one.fields.tags.component",
            "detail.cards.one.fields.comments.component",
        ]
    );
}

#[test]
fn an_empty_text_does_not_lock_the_editor() {
    let minimal = "modules:\n  acme-review:\n    entity: acme_review\n";
    let page = content(
        &rendered(minimal, Style::Meteor),
        "generated/page/acme-review-detail/acme-review-detail.html.twig",
    );
    assert!(
        page.contains(":model-value=\"item.text || '<p></p>'\"")
            && page.contains(
                "@update:model-value=\"item.text = $event === '<p></p>' ? null : $event || null\""
            ),
        "{page}"
    );
}

#[test]
fn errors_say_where_they_are() {
    let message = |source: &str| parse(source).unwrap_err().to_string();
    assert_eq!(
        message(
            "modules:\n  acme-review:\n    listing:\n      columns:\n        title: { inlineEdit: maybe }\n"
        ),
        "modules.acme-review.listing.columns.title.inlineEdit: invalid type: string \"maybe\", expected a boolean"
    );
    assert!(message("modules:\n  a-b: {\n").contains("in line"));
}

/// The example names every key and every component type of the schema, and
/// the crate reads it.
#[test]
fn the_format_example_is_complete() {
    let config = parse(crate::FORMAT).unwrap();
    assert_eq!(config.modules.len(), 1);
    fn keys<'a>(node: &'a serde_json::Value, found: &mut Vec<&'a str>) {
        match node {
            serde_json::Value::Object(map) => {
                if let Some(properties) = map.get("properties").and_then(|node| node.as_object()) {
                    found.extend(properties.keys().map(String::as_str));
                }
                found.extend(map.get("const").and_then(|value| value.as_str()));
                map.values().for_each(|value| keys(value, found));
            }
            serde_json::Value::Array(values) => values.iter().for_each(|value| keys(value, found)),
            _ => {}
        }
    }
    let schema: serde_json::Value = serde_json::from_str(crate::SCHEMA).unwrap();
    let mut found = Vec::new();
    keys(&schema, &mut found);
    assert!(found.len() > 40, "{found:?}");
    for key in found {
        let named = [
            format!("{key}:"),
            format!("type: {key} "),
            format!("type: {key},"),
        ];
        assert!(
            named.iter().any(|named| crate::FORMAT.contains(named)),
            "{key}"
        );
    }
}

#[test]
fn a_locale_without_texts_of_its_own_is_named() {
    let untranslated = |source: &str| resolved(source).0.untranslated;
    let head = "modules:\n  acme-review:\n    entity: acme_review\n";
    assert_eq!(untranslated(head), ["de-DE"]);
    let page = "    detail: { auto: false, cards: { one: { title: { de-DE: Eins }, fields: { title: { label: { de-DE: Titel } } } } } }\n";
    let list = |label: &str| {
        format!(
            "{head}    title: {{ de-DE: Bewertungen }}\n{page}    listing: {{ auto: false, columns: {{ rating: {{ {label} }} }} }}\n"
        )
    };
    assert_eq!(untranslated(&list("position: 1")), ["de-DE"]);
    assert!(untranslated(&list("label: { de-DE: Sterne }")).is_empty());
    assert!(untranslated(&format!("{head}    locales: {{ en-GB: {{}} }}\n")).is_empty());
}

/// A new record starts with what its switches show.
#[test]
fn switches_of_a_new_record_are_off() {
    let files = rendered(
        "modules:\n  acme-review:\n    entity: acme_review\n",
        Style::Meteor,
    );
    let created = "this.item = this.repository.create();\n                this.item.active = false;\n\n                return";
    assert!(files.iter().any(|file| file.content.contains(created)));
}
