//! Store API routes and storefront pages of an entity.

use std::collections::BTreeMap;
use std::path::Path;

use swlsp_uriutil::file_uri;
use tempfile::TempDir;

use super::{ctx, index_source, path_string, php_index, raw, write};
use crate::scaffold::{Provider, ShopwareRequest, ShopwareResponse};

const DAL: &str = "Shopware\\Core\\Framework\\DataAbstractionLayer";

const COMPOSER: &str = r#"{
  "name": "acme/blog",
  "type": "shopware-platform-plugin",
  "require": {
    "shopware/core": "~6.7"
  },
  "autoload": {"psr-4": {"Acme\\Blog\\": "src/"}},
  "extra": {"shopware-plugin-class": "Acme\\Blog\\AcmeBlog"}
}
"#;

const POST_FIELDS: &str = "\
(new IdField('id', 'id'))->addFlags(new PrimaryKey(), new Required(), new ApiAware()),
(new StringField('title', 'title'))->addFlags(new ApiAware()),
(new LongTextField('teaser', 'teaser'))->addFlags(new ApiAware()),
(new LongTextField('content', 'content'))->addFlags(new ApiAware(), new AllowHtml()),
(new LongTextField('internal_note', 'internalNote')),
(new BoolField('active', 'active'))->addFlags(new ApiAware()),
(new DateTimeField('published_at', 'publishedAt')),
(new FkField('cover_id', 'coverId', MediaDefinition::class)),
(new ManyToOneAssociationField('cover', 'cover_id', MediaDefinition::class, 'id', false)),";

const TAG_FIELDS: &str = "\
(new IdField('id', 'id'))->addFlags(new PrimaryKey(), new Required(), new ApiAware()),
(new StringField('name', 'name'))->addFlags(new ApiAware()),";

struct Plugin {
    root: TempDir,
    _cache: TempDir,
    provider: Provider,
}

fn definition(class: &str, entity: &str, fields: &str) -> String {
    let imports: String = [
        "BoolField",
        "DateField",
        "DateTimeField",
        "FkField",
        "IdField",
        "LongTextField",
        "ManyToOneAssociationField",
        "StringField",
        "Flag\\AllowHtml",
        "Flag\\ApiAware",
        "Flag\\PrimaryKey",
        "Flag\\Required",
    ]
    .iter()
    .map(|name| format!("use {DAL}\\Field\\{name};\n"))
    .collect();
    format!(
        "<?php declare(strict_types=1);

namespace Acme\\Blog\\Content\\{class};

use Shopware\\Core\\Content\\Media\\MediaDefinition;
use {DAL}\\EntityDefinition;
use {DAL}\\FieldCollection;
{imports}
class {class}Definition extends EntityDefinition
{{
    public const ENTITY_NAME = '{entity}';

    public function getEntityName(): string
    {{
        return self::ENTITY_NAME;
    }}

    public function getEntityClass(): string
    {{
        return {class}Entity::class;
    }}

    public function getCollectionClass(): string
    {{
        return {class}Collection::class;
    }}

    protected function defineFields(): FieldCollection
    {{
        return new FieldCollection([
{fields}
        ]);
    }}
}}
"
    )
}

fn plugin() -> Plugin {
    plugin_with(POST_FIELDS, &[])
}

fn plugin_with(post_fields: &str, more: &[(&str, &str, &str)]) -> Plugin {
    let root = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let php = php_index(cache.path());
    let index = |path: &str, source: &str| {
        let path = root.path().join(path);
        write(&path, source);
        index_source(&php, &path, source);
    };
    index(
        "vendor/shopware/core/EntityDefinition.php",
        &format!("<?php namespace {DAL}; abstract class EntityDefinition {{}}"),
    );
    index(
        "vendor/shopware/core/MediaDefinition.php",
        "<?php namespace Shopware\\Core\\Content\\Media;
class MediaDefinition extends \\Shopware\\Core\\Framework\\DataAbstractionLayer\\EntityDefinition {
    public const ENTITY_NAME = 'media';
    public function getEntityName(): string { return self::ENTITY_NAME; }
}",
    );
    index(
        "plugin/src/Content/BlogPost/BlogPostDefinition.php",
        &definition("BlogPost", "acme_blog_post", post_fields),
    );
    index(
        "plugin/src/Content/BlogTag/BlogTagDefinition.php",
        &definition("BlogTag", "acme_blog_tag", TAG_FIELDS),
    );
    for (class, entity, fields) in more {
        index(
            &format!("plugin/src/Content/{class}/{class}Definition.php"),
            &definition(class, entity, fields),
        );
    }
    write(root.path().join("plugin/composer.json"), COMPOSER);
    write(
        root.path()
            .join("plugin/src/Resources/config/services.yaml"),
        "services:\n  Acme\\Blog\\:\n    resource: '../../'\n",
    );
    let provider = Provider::new(&path_string(root.path()), Some(php), None, None);
    Plugin {
        root,
        _cache: cache,
        provider,
    }
}

impl Plugin {
    fn create(&self, kind: &str, name: &str) -> crate::scaffold::Result<ShopwareResponse> {
        self.provider.create_shopware(
            &ctx(),
            Some(&raw(&ShopwareRequest {
                kind: kind.to_owned(),
                directory_uri: file_uri(&path_string(self.root.path().join("plugin"))),
                name: name.to_owned(),
                options: Default::default(),
            })),
        )
    }

    /// The inserted text by path relative to the plugin.
    fn texts(&self, response: &ShopwareResponse) -> BTreeMap<String, String> {
        let base = file_uri(&path_string(self.root.path().join("plugin")));
        let mut texts = BTreeMap::new();
        for change in &response.edit.as_ref().unwrap().document_changes {
            let Some(document) = &change.text_document else {
                continue;
            };
            let path = document.uri.strip_prefix(&base).unwrap();
            let text: String = change.edits.iter().map(|e| e.new_text.as_str()).collect();
            texts.insert(path.trim_start_matches('/').to_owned(), text);
        }
        texts
    }

    fn save(&self, texts: &BTreeMap<String, String>) {
        for (path, text) in texts {
            if path != "composer.json" {
                write(self.root.path().join("plugin").join(path), text);
            }
        }
    }

    fn write(&self, path: impl AsRef<Path>, source: &str) {
        write(self.root.path().join("plugin").join(path), source);
    }
}

fn assert_contains(source: &str, expected: &[&str]) {
    for expected in expected {
        assert!(source.contains(expected), "{expected} in {source}");
    }
}

#[test]
fn a_page_brings_the_routes_it_reads_from() {
    let plugin = plugin();
    let response = plugin.create("storefront-page", "acme_blog_post").unwrap();
    let texts = plugin.texts(&response);
    assert_eq!(texts.len(), 19, "{:?}", texts.keys());
    assert!(
        response
            .primary_file_uri
            .ends_with("/src/Storefront/Controller/BlogPostController.php")
    );

    assert_contains(
        &texts["src/Content/BlogPost/SalesChannel/BlogPostDetailRoute.php"],
        &[
            "namespace Acme\\Blog\\Content\\BlogPost\\SalesChannel;",
            "use Acme\\Blog\\Content\\BlogPost\\BlogPostCollection;",
            "#[AsAlias(AbstractBlogPostDetailRoute::class)]",
            "private readonly EntityRepository $acmeBlogPostRepository,",
            "path: '/store-api/acme-blog-post/{blogPostId}',",
            "$criteria->addFilter(new EqualsFilter('active', true));",
            "use Shopware\\Core\\Defaults;",
            "new EqualsFilter('publishedAt', null),",
            "new RangeFilter('publishedAt', [RangeFilter::LTE => $now]),",
        ],
    );
    assert_contains(
        &texts["src/Storefront/Page/BlogPost/BlogPostListPageLoader.php"],
        &[
            "use Acme\\Blog\\Content\\BlogPost\\SalesChannel\\AbstractBlogPostListRoute;",
            "new FieldSorting('publishedAt', FieldSorting::DESCENDING),",
            "$criteria->addAssociation('cover');",
        ],
    );
    assert_contains(
        &texts["src/Storefront/Controller/BlogPostController.php"],
        &["'@AcmeBlog/storefront/page/blog-post/index.html.twig'"],
    );
    assert_contains(
        &texts["src/Resources/views/storefront/page/blog-post/detail.html.twig"],
        &[
            "{{ blogPost.title }}",
            "{{ blogPost.teaser|nl2br }}",
            "{{ blogPost.content|sw_sanitize }}",
            "media: blogPost.cover,",
        ],
    );
    assert_eq!(
        texts["src/Resources/config/routes.yaml"],
        "acme_blog_store_api:\n  resource: '../../Content/**/*Route.php'\n  type: attribute\n\n\
         acme_blog_storefront:\n  resource: '../../Storefront/**/*Controller.php'\n  type: attribute\n"
    );
    assert_eq!(
        texts["composer.json"],
        ",\n    \"shopware/storefront\": \"~6.7\""
    );
    for (path, text) in &texts {
        assert!(
            !text.contains("%Class%") && !text.contains("%property%"),
            "{path}"
        );
    }
    assert_eq!(
        response.notes,
        [
            "The Store API leaves out fields without the ApiAware flag: internalNote, publishedAt, cover. Set apiAware, or associationApiAware for an association, on those that customers may read.",
            "The routes return a record only if active is true and publishedAt is empty or in the past.",
            "The pages do not print internalNote: they are not ApiAware. For those that customers may read, set apiAware and print them in the templates.",
            "The title and the field labels of the pages are English in the de-DE snippet file too; translate them.",
        ]
    );
}

#[test]
fn a_second_entity_needs_no_new_configuration() {
    let plugin = plugin();
    let routes = plugin.create("store-api-route", "acme_blog_post").unwrap();
    let texts = plugin.texts(&routes);
    assert_eq!(texts.len(), 7, "{:?}", texts.keys());
    plugin.save(&texts);

    // The page uses the routes that exist and adds its own import.
    let page = plugin.texts(&plugin.create("storefront-page", "acme_blog_post").unwrap());
    assert!(!page.keys().any(|path| path.contains("SalesChannel")));
    assert_eq!(
        page["src/Resources/config/routes.yaml"],
        "\nacme_blog_storefront:\n  resource: '../../Storefront/**/*Controller.php'\n  type: attribute\n"
    );

    let response = plugin.create("store-api-route", "acme_blog_tag").unwrap();
    let texts = plugin.texts(&response);
    assert_eq!(texts.len(), 6, "{:?}", texts.keys());
    assert!(!texts["src/Content/BlogTag/SalesChannel/BlogTagListRoute.php"].contains("'active'"));
    assert_eq!(
        response.notes,
        [
            "Every acme_blog_tag is public: no field like active, publishedAt or validUntil says otherwise."
        ]
    );
}

/// Nothing depends on an entity being an article: other names decide what
/// customers see, and its short fields are all there is to print.
#[test]
fn an_entity_without_texts_shows_its_fields() {
    let fields = "\
(new IdField('id', 'id'))->addFlags(new PrimaryKey(), new Required()),
(new StringField('street', 'street'))->addFlags(new ApiAware()),
(new StringField('opening_hours', 'openingHours'))->addFlags(new ApiAware()),
(new StringField('manager_phone', 'managerPhone')),
(new BoolField('enabled', 'enabled')),
(new BoolField('parking', 'parking'))->addFlags(new ApiAware()),
(new DateTimeField('valid_from', 'validFrom')),
(new DateField('valid_until', 'validUntil'))->addFlags(new ApiAware()),
(new DateTimeField('starts_at', 'startsAt')),";
    let plugin = plugin_with(POST_FIELDS, &[("Branch", "acme_branch", fields)]);
    let response = plugin.create("storefront-page", "acme_branch").unwrap();
    let texts = plugin.texts(&response);
    let route = &texts["src/Content/Branch/SalesChannel/BranchListRoute.php"];
    assert_contains(
        route,
        &[
            "$now = (new \\DateTimeImmutable())->format(Defaults::STORAGE_DATE_TIME_FORMAT);",
            "$today = (new \\DateTimeImmutable())->format(Defaults::STORAGE_DATE_FORMAT);",
            "$criteria->addFilter(new EqualsFilter('enabled', true));",
            "new RangeFilter('validFrom', [RangeFilter::LTE => $now]),",
            "new RangeFilter('validUntil', [RangeFilter::GTE => $today]),",
        ],
    );
    assert!(!route.contains("startsAt"));
    let detail = &texts["src/Resources/views/storefront/page/branch/detail.html.twig"];
    assert_contains(
        detail,
        &[
            "{{ branch.openingHours }}",
            "{% if branch.parking is not null %}",
            "{{ branch.validUntil|format_date('medium', locale=app.request.locale) }}",
        ],
    );
    assert!(!detail.contains("managerPhone") && !detail.contains("enabled"));
    assert_contains(
        &texts["src/Resources/snippet/acme-blog-branch.en-GB.json"],
        &["\"openingHours\": \"Opening hours\"", "\"yes\": \"Yes\""],
    );
    assert_contains(
        &response.notes.join("\n"),
        &[
            "only if enabled is true, validFrom is empty or in the past and validUntil is empty or in the future.",
            "The routes do not look at parking, startsAt.",
            "The pages do not print managerPhone, validFrom, startsAt: they",
        ],
    );
}

/// The records of a customer are for that customer only, also when they lead
/// there through another entity.
#[test]
fn records_of_a_customer_need_the_login() {
    let registration = "\
(new IdField('id', 'id'))->addFlags(new PrimaryKey(), new Required()),
(new FkField('customer_id', 'customerId', \\Shopware\\Core\\Checkout\\Customer\\CustomerDefinition::class))->addFlags(new Required()),
(new ManyToOneAssociationField('customer', 'customer_id', \\Shopware\\Core\\Checkout\\Customer\\CustomerDefinition::class, 'id', false)),
(new FkField('post_id', 'postId', \\Acme\\Blog\\Content\\BlogPost\\BlogPostDefinition::class)),";
    let service_case = "\
(new IdField('id', 'id'))->addFlags(new PrimaryKey(), new Required()),
(new FkField('registration_id', 'registrationId', \\Acme\\Blog\\Content\\Registration\\RegistrationDefinition::class))->addFlags(new Required()),
(new ManyToOneAssociationField('registration', 'registration_id', \\Acme\\Blog\\Content\\Registration\\RegistrationDefinition::class, 'id', false)),";
    let repair = "\
(new IdField('id', 'id'))->addFlags(new PrimaryKey(), new Required()),
(new FkField('order_id', 'orderId', \\Shopware\\Core\\Checkout\\Order\\OrderDefinition::class)),
(new ManyToOneAssociationField('order', 'order_id', \\Shopware\\Core\\Checkout\\Order\\OrderDefinition::class, 'id', false)),";
    let registrations = format!(
        "{POST_FIELDS}\n(new \\{DAL}\\Field\\OneToManyAssociationField('registrations', \\Acme\\Blog\\Content\\Registration\\RegistrationDefinition::class, 'post_id')),"
    );
    let plugin = plugin_with(
        &registrations,
        &[
            ("Registration", "acme_registration", registration),
            ("ServiceCase", "acme_service_case", service_case),
            ("Repair", "acme_repair", repair),
        ],
    );
    for (class, entity, path) in [
        ("Registration", "acme_registration", "customerId"),
        (
            "ServiceCase",
            "acme_service_case",
            "registration.customerId",
        ),
        ("Repair", "acme_repair", "order.orderCustomer.customerId"),
    ] {
        let response = plugin.create("storefront-page", entity).unwrap();
        let texts = plugin.texts(&response);
        for route in ["ListRoute", "DetailRoute"] {
            assert_contains(
                &texts[&format!("src/Content/{class}/SalesChannel/{class}{route}.php")],
                &[
                    "throw CustomerException::customerNotLoggedIn();",
                    &format!("new EqualsFilter('{path}', $customerId)"),
                    &format!("defaults: ['_entity' => '{entity}', '_loginRequired' => true],"),
                ],
            );
        }
        assert_contains(
            &texts[&format!("src/Storefront/Controller/{class}Controller.php")],
            &["['_routeScope' => ['storefront'], '_loginRequired' => true]"],
        );
        let notes = response.notes.join("\n");
        assert_contains(&notes, &[&format!("belongs to a customer ({path})")]);
        assert!(!notes.contains("is public"), "{notes}");
    }

    // The post itself is public, the registrations for it are not.
    let response = plugin.create("store-api-route", "acme_blog_post").unwrap();
    assert_contains(
        &plugin.texts(&response)["src/Content/BlogPost/SalesChannel/BlogPostListRoute.php"],
        &["$criteria->removeAssociation('registrations');"],
    );
    assert_contains(
        &response.notes.join("\n"),
        &["The routes never return registrations"],
    );
}

/// A comment waits for its approval, also when a caller of the Store API
/// loads it with the post.
#[test]
fn what_a_merchant_releases_is_filtered_in_associations() {
    let comments = "(new \\Shopware\\Core\\Framework\\DataAbstractionLayer\\Field\\OneToManyAssociationField('comments', \\Acme\\Blog\\Content\\BlogComment\\BlogCommentDefinition::class, 'post_id')),";
    let comment = "\
(new IdField('id', 'id'))->addFlags(new PrimaryKey(), new Required()),
(new BoolField('approved', 'approved')),
(new FkField('post_id', 'postId', \\Acme\\Blog\\Content\\BlogPost\\BlogPostDefinition::class)),";
    let plugin = plugin_with(
        &format!("{POST_FIELDS}\n{comments}"),
        &[("BlogComment", "acme_blog_comment", comment)],
    );
    let response = plugin.create("storefront-page", "acme_blog_post").unwrap();
    let texts = plugin.texts(&response);
    for route in ["BlogPostListRoute", "BlogPostDetailRoute"] {
        assert_contains(
            &texts[&format!("src/Content/BlogPost/SalesChannel/{route}.php")],
            &[
                "if ($criteria->hasAssociation('comments')) {",
                "$criteria->getAssociation('comments')->addFilter(new EqualsFilter('approved', true));",
            ],
        );
    }
    let notes = response.notes.join("\n");
    assert_contains(
        &notes,
        &[
            "The routes return comments only if approved is true.",
            "The pages do not show comments.",
        ],
    );
}

#[test]
fn an_import_in_any_format_is_kept() {
    let plugin = plugin();
    for (file, source, covered) in [
        (
            "routes.xml",
            "<routes>\n  <import resource=\"../../Content\" type=\"attribute\"/>\n</routes>",
            true,
        ),
        (
            "routes.php",
            "<?php return static function ($routes) {\n    $routes->import('../../**/*Route.php', 'attribute');\n};",
            true,
        ),
        (
            "routes.yml",
            "# resource: '../../Content/**/*Route.php'\nother:\n  resource: '../../Controller/*Controller.php'\n",
            false,
        ),
    ] {
        let path = format!("src/Resources/config/{file}");
        plugin.write(&path, source);
        let texts = plugin.texts(&plugin.create("store-api-route", "acme_blog_post").unwrap());
        assert_eq!(
            texts.contains_key("src/Resources/config/routes.yaml"),
            !covered,
            "{file}"
        );
        std::fs::remove_file(plugin.root.path().join("plugin").join(path)).unwrap();
    }
}

#[test]
fn what_is_missing_is_said() {
    let plugin = plugin();
    let error = plugin
        .create("storefront-page", "blog_post")
        .unwrap_err()
        .to_string();
    assert_contains(&error, &["acme_blog_post, acme_blog_tag"]);

    plugin.write("src/Resources/config/services.yaml", "services: {}\n");
    plugin.write(
        "composer.json",
        &COMPOSER.replace("\"shopware/core\": \"~6.7\"", "\"php\": \"*\""),
    );
    let notes = plugin
        .create("storefront-page", "acme_blog_tag")
        .unwrap()
        .notes
        .join("\n");
    assert_contains(
        &notes,
        &[
            "add shopware/storefront",
            "with a resource for Acme\\Blog\\.",
        ],
    );
}
