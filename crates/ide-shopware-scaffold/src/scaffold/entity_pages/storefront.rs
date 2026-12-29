//! The storefront pages of an entity: a list and a detail page, each with
//! its page class, loader and event, and a controller for both.

use serde_json::json;
use swlsp_shopware_adminmodule::{EntityField, Kind, humanize};
use swlsp_textutil::case::plural;

use super::{Target, camel_case, fill};
use crate::scaffold::shopware::{GeneratedFile, generated, indented_sorted_json};
use crate::scaffold::{paths, snake_case};

const CONTROLLER: &str = r"
<?php declare(strict_types=1);

namespace %plugin%\Storefront\Controller;

use %plugin%\Storefront\Page\%Class%\%Class%DetailPageLoader;
use %plugin%\Storefront\Page\%Class%\%Class%ListPageLoader;
use %RouteAttribute%;
use Shopware\Core\System\SalesChannel\SalesChannelContext;
use Shopware\Storefront\Controller\StorefrontController;
use Symfony\Component\HttpFoundation\Request;
use Symfony\Component\HttpFoundation\Response;

/**
 * Read data through the page loaders, and those through the Store API routes, never from a repository.
 */
#[Route(defaults: ['_routeScope' => ['storefront']%login%])]
class %Class%Controller extends StorefrontController
{
    public function __construct(
        private readonly %Class%ListPageLoader $listPageLoader,
        private readonly %Class%DetailPageLoader $detailPageLoader,
    ) {
    }

    #[Route(
        path: '/%path%',
        name: 'frontend.%route%.list',
        methods: ['GET'],
    )]
    public function list(Request $request, SalesChannelContext $context): Response
    {
        return $this->renderStorefront('@%Bundle%/storefront/page/%path%/index.html.twig', [
            'page' => $this->listPageLoader->load($request, $context),
        ]);
    }

    #[Route(
        path: '/%path%/{%property%Id}',
        name: 'frontend.%route%.detail',
        requirements: ['%property%Id' => '[0-9a-f]{32}'],
        methods: ['GET'],
    )]
    public function detail(string $%property%Id, Request $request, SalesChannelContext $context): Response
    {
        return $this->renderStorefront('@%Bundle%/storefront/page/%path%/detail.html.twig', [
            'page' => $this->detailPageLoader->load($%property%Id, $request, $context),
        ]);
    }
}
";

const LIST_PAGE: &str = r"
<?php declare(strict_types=1);

namespace %plugin%\Storefront\Page\%Class%;

use %CollectionClass%;
use Shopware\Core\Framework\DataAbstractionLayer\Search\EntitySearchResult;
use Shopware\Storefront\Page\Page;

class %Class%ListPage extends Page
{
    /**
     * @var EntitySearchResult<%Collection%>
     */
    protected EntitySearchResult $result;

    /**
     * @return EntitySearchResult<%Collection%>
     */
    public function getResult(): EntitySearchResult
    {
        return $this->result;
    }

    /**
     * @param EntitySearchResult<%Collection%> $result
     */
    public function setResult(EntitySearchResult $result): void
    {
        $this->result = $result;
    }
}
";

const DETAIL_PAGE: &str = r"
<?php declare(strict_types=1);

namespace %plugin%\Storefront\Page\%Class%;

use %EntityClass%;
use Shopware\Storefront\Page\Page;

class %Class%DetailPage extends Page
{
    protected %Entity% $%property%;

    public function get%Class%(): %Entity%
    {
        return $this->%property%;
    }

    public function set%Class%(%Entity% $%property%): void
    {
        $this->%property% = $%property%;
    }
}
";

const EVENT: &str = r"
<?php declare(strict_types=1);

namespace %plugin%\Storefront\Page\%Class%;

use Shopware\Core\System\SalesChannel\SalesChannelContext;
use Shopware\Storefront\Page\PageLoadedEvent;
use Symfony\Component\HttpFoundation\Request;

class %Page%LoadedEvent extends PageLoadedEvent
{
    public function __construct(
        protected %Page% $page,
        SalesChannelContext $salesChannelContext,
        Request $request,
    ) {
        parent::__construct($salesChannelContext, $request);
    }

    public function getPage(): %Page%
    {
        return $this->page;
    }
}
";

const LIST_LOADER: &str = r"
<?php declare(strict_types=1);

namespace %plugin%\Storefront\Page\%Class%;

use %namespace%\Abstract%Class%ListRoute;
use Shopware\Core\Framework\DataAbstractionLayer\Search\Criteria;
use Shopware\Core\Framework\DataAbstractionLayer\Search\Sorting\FieldSorting;
use Shopware\Core\System\SalesChannel\SalesChannelContext;
use Shopware\Storefront\Page\GenericPageLoader;
use Shopware\Storefront\Page\GenericPageLoaderInterface;
use Symfony\Component\DependencyInjection\Attribute\Autowire;
use Symfony\Component\HttpFoundation\Request;
use Symfony\Contracts\EventDispatcher\EventDispatcherInterface;
use Symfony\Contracts\Translation\TranslatorInterface;

class %Class%ListPageLoader
{
    private const LIMIT = 12;

    public function __construct(
        #[Autowire(service: GenericPageLoader::class)]
        private readonly GenericPageLoaderInterface $genericPageLoader,
        private readonly Abstract%Class%ListRoute $listRoute,
        private readonly EventDispatcherInterface $eventDispatcher,
        private readonly TranslatorInterface $translator,
    ) {
    }

    public function load(Request $request, SalesChannelContext $context): %Class%ListPage
    {
        $page = %Class%ListPage::createFrom($this->genericPageLoader->load($request, $context));
        $page->getMetaInformation()?->setMetaTitle($this->translator->trans('%snippet%.title'));

        $criteria = new Criteria();
        $criteria->setLimit(self::LIMIT);
        $criteria->setOffset((max(1, $request->query->getInt('p', 1)) - 1) * self::LIMIT);
        $criteria->setTotalCountMode(Criteria::TOTAL_COUNT_MODE_EXACT);
        $criteria->addSorting(
            new FieldSorting('%sorting%', FieldSorting::DESCENDING),
            new FieldSorting('id'),
        );%association%
        $page->setResult($this->listRoute->load($criteria, $context)->getResult());

        $this->eventDispatcher->dispatch(new %Class%ListPageLoadedEvent($page, $context, $request));

        return $page;
    }
}
";

const DETAIL_LOADER: &str = r"
<?php declare(strict_types=1);

namespace %plugin%\Storefront\Page\%Class%;

use %namespace%\Abstract%Class%DetailRoute;
use Shopware\Core\Framework\DataAbstractionLayer\Search\Criteria;
use Shopware\Core\System\SalesChannel\SalesChannelContext;
use Shopware\Storefront\Page\GenericPageLoader;
use Shopware\Storefront\Page\GenericPageLoaderInterface;
use Symfony\Component\DependencyInjection\Attribute\Autowire;
use Symfony\Component\HttpFoundation\Request;
use Symfony\Contracts\EventDispatcher\EventDispatcherInterface;

class %Class%DetailPageLoader
{
    public function __construct(
        #[Autowire(service: GenericPageLoader::class)]
        private readonly GenericPageLoaderInterface $genericPageLoader,
        private readonly Abstract%Class%DetailRoute $detailRoute,
        private readonly EventDispatcherInterface $eventDispatcher,
    ) {
    }

    public function load(string $%property%Id, Request $request, SalesChannelContext $context): %Class%DetailPage
    {
        $criteria = new Criteria();%association%
        $%property% = $this->detailRoute->load($%property%Id, $criteria, $context)->get%Class%();

        $page = %Class%DetailPage::createFrom($this->genericPageLoader->load($request, $context));
        $page->set%Class%($%property%);%meta%

        $this->eventDispatcher->dispatch(new %Class%DetailPageLoadedEvent($page, $context, $request));

        return $page;
    }
}
";

const LIST_TWIG: &str = r#"
{% sw_extends '@Storefront/storefront/base.html.twig' %}

{% block base_content %}
    {% block page_%block%_list %}
        <h1>{{ '%snippet%.title'|trans|sw_sanitize }}</h1>

        {% block page_%block%_list_items %}
            <div class="row">
                {% for %property% in page.result.entities %}
                    {% block page_%block%_list_item %}
                        {% set detailUrl = path('frontend.%route%.detail', { %property%Id: %property%.id }) %}

                        <div class="col-md-6 col-lg-4 mb-4">
                            <div class="card h-100">%list_picture%
                                <div class="card-body">
                                    <h2 class="card-title h5">
                                        <a href="{{ detailUrl }}">{{ %label% }}</a>
                                    </h2>%list_date%%list_text%
                                </div>
                            </div>
                        </div>
                    {% endblock %}
                {% else %}
                    {% block page_%block%_list_empty %}
                        <p class="col">{{ '%snippet%.empty'|trans|sw_sanitize }}</p>
                    {% endblock %}
                {% endfor %}
            </div>
        {% endblock %}

        {% block page_%block%_list_pagination %}
            {% set criteria = page.result.criteria %}
            {% set currentPage = (criteria.offset / criteria.limit) + 1 %}
            {% set lastPage = (page.result.total / criteria.limit)|round(0, 'ceil') %}

            {% if lastPage > 1 %}
                <nav class="d-flex justify-content-between">
                    {% if currentPage > 1 %}
                        <a href="{{ path('frontend.%route%.list', { p: currentPage - 1 }) }}" rel="prev">{{ '%snippet%.previous'|trans|sw_sanitize }}</a>
                    {% endif %}

                    {% if currentPage < lastPage %}
                        <a class="ms-auto" href="{{ path('frontend.%route%.list', { p: currentPage + 1 }) }}" rel="next">{{ '%snippet%.next'|trans|sw_sanitize }}</a>
                    {% endif %}
                </nav>
            {% endif %}
        {% endblock %}
    {% endblock %}
{% endblock %}
"#;

const DETAIL_TWIG: &str = r#"
{% sw_extends '@Storefront/storefront/base.html.twig' %}

{% block base_content %}
    {% set %property% = page.%property% %}

    {% block page_%block%_detail %}
        <article>
            <h1>{{ %label% }}</h1>%detail_date%%detail_picture%%detail_texts%%detail_facts%
        </article>

        {% block page_%block%_detail_back %}
            <p>
                <a href="{{ path('frontend.%route%.list') }}">{{ '%snippet%.back'|trans|sw_sanitize }}</a>
            </p>
        {% endblock %}
    {% endblock %}
{% endblock %}
"#;

/// The files of the pages and the path of their controller.
pub(super) fn files(target: &Target, route_attribute: &str) -> (Vec<GeneratedFile>, String) {
    let class = target.class();
    let path = snake_case(class).replace('_', "-");
    let mut placeholders = target.placeholders();
    let snippet = format!(
        "{}.{}",
        camel_case(&placeholders["Bundle"]),
        target.property()
    );
    placeholders.extend(expressions(target, &snippet));
    placeholders.extend([
        ("RouteAttribute", route_attribute.to_owned()),
        ("path", path.clone()),
        ("snippet", snippet.clone()),
        ("login", target.login()),
        ("block", target.spec.entity_name.clone()),
    ]);

    let source = target.plugin.source_root.as_str();
    let controller = paths::join(&[
        source,
        "Storefront",
        "Controller",
        &format!("{class}Controller.php"),
    ]);
    let mut files = vec![generated(
        controller.clone(),
        fill(CONTROLLER, &placeholders),
    )];
    for (page, page_source, loader_source) in [
        (format!("{class}ListPage"), LIST_PAGE, LIST_LOADER),
        (format!("{class}DetailPage"), DETAIL_PAGE, DETAIL_LOADER),
    ] {
        placeholders.insert("Page", page.clone());
        for (suffix, template) in [
            ("", page_source),
            ("LoadedEvent", EVENT),
            ("Loader", loader_source),
        ] {
            files.push(generated(
                paths::join(&[
                    source,
                    "Storefront",
                    "Page",
                    class,
                    &format!("{page}{suffix}.php"),
                ]),
                fill(template, &placeholders),
            ));
        }
    }
    for (name, template) in [("index", LIST_TWIG), ("detail", DETAIL_TWIG)] {
        files.push(generated(
            paths::join(&[
                source,
                "Resources",
                "views",
                "storefront",
                "page",
                &path,
                &format!("{name}.html.twig"),
            ]),
            fill(template, &placeholders),
        ));
    }
    files.extend(snippets(target, source, &path, &snippet));
    (files, controller)
}

/// The parts that depend on the fields of the entity.
fn expressions(target: &Target, snippet: &str) -> [(&'static str, String); 11] {
    let property = target.property();
    let value = |field: &EntityField| {
        if field.translated {
            format!("{property}.translated.{}", field.name)
        } else {
            format!("{property}.{}", field.name)
        }
    };
    let entity = target.spec.entity_name.as_str();
    let date = |indent: &str, class: &str| {
        target.date().map_or_else(String::new, |field| {
            let value = value(field);
            format!(
                "\n\n{indent}{{% if {value} %}}\n{indent}    <p class=\"{class}\">{{{{ {value}|format_date('long', locale=app.request.locale) }}}}</p>\n{indent}{{% endif %}}"
            )
        })
    };
    let picture = |indent: &str, name: &str, class: &str, sizes: &str| {
        target.picture().map_or_else(String::new, |field| {
            let value = value(field);
            format!(
                "\n{indent}{{% if {value} %}}\n{indent}    {{% sw_thumbnails '{name}' with {{\n{indent}        media: {value},\n{indent}        sizes: {{ {sizes} }},\n{indent}        attributes: {{ class: '{class}' }}\n{indent}    }} %}}\n{indent}{{% endif %}}"
            )
        })
    };
    // A short text introduces a record better than its content.
    let teaser = target
        .texts()
        .find(|field| !field.allow_html)
        .or_else(|| target.texts().next())
        .map_or_else(String::new, |field| {
            let value = value(field);
            let indent = " ".repeat(36);
            format!(
                "\n\n{indent}{{% if {value} %}}\n{indent}    <p class=\"card-text\">{{{{ {value}|striptags|u.truncate(200, '…') }}}}</p>\n{indent}{{% endif %}}"
            )
        });
    let texts = target
        .texts()
        .map(|field| {
            let value = value(field);
            let output = if field.allow_html {
                format!("<div>{{{{ {value}|sw_sanitize }}}}</div>")
            } else {
                format!("<p>{{{{ {value}|nl2br }}}}</p>")
            };
            format!(
                "\n\n            {{% block page_{entity}_detail_{} %}}\n                {{% if {value} %}}\n                    {output}\n                {{% endif %}}\n            {{% endblock %}}",
                snake_case(&field.name)
            )
        })
        .collect();
    let association = target
        .picture()
        .map(|field| format!("\n        $criteria->addAssociation('{}');", field.name));
    let meta = target.label().map_or_else(String::new, |field| {
        let value = if field.translated {
            format!("getTranslation('{}')", field.name)
        } else {
            format!("get('{}')", field.name)
        };
        format!(
            "\n        $page->getMetaInformation()?->setMetaTitle((string) ${property}->{value});"
        )
    });
    [
        (
            "label",
            target
                .label()
                .map_or_else(|| format!("{property}.id"), value),
        ),
        (
            "sorting",
            target
                .date()
                .map_or_else(|| "createdAt".to_owned(), |field| field.name.clone()),
        ),
        ("association", association.unwrap_or_default() + "\n"),
        ("meta", meta),
        (
            "list_date",
            date("                                    ", "text-muted"),
        ),
        ("detail_date", date("            ", "text-muted")),
        (
            "list_picture",
            picture(
                "                                ",
                &format!("{}-list", target.route()),
                "card-img-top mb-3",
                "default: '400px'",
            ),
        ),
        (
            "detail_picture",
            picture(
                "            ",
                &format!("{}-detail", target.route()),
                "img-fluid mb-4",
                "default: '1200px'",
            )
            .replacen('\n', "\n\n", 1),
        ),
        ("list_text", teaser),
        ("detail_texts", texts),
        ("detail_facts", facts(target, snippet, value)),
    ]
}

/// The numbers, dates and short texts of a record, each with its label.
fn facts(target: &Target, snippet: &str, value: impl Fn(&EntityField) -> String) -> String {
    let rows: String = target
        .facts()
        .map(|field| {
            let value = value(field);
            let (condition, output) = match field.kind {
                Kind::Bool => (
                    "is not null",
                    format!("({value} ? '{snippet}.yes' : '{snippet}.no')|trans|sw_sanitize"),
                ),
                Kind::Float => (
                    "is not null",
                    format!("{value}|format_number(locale=app.request.locale)"),
                ),
                Kind::Date => (
                    "is not null",
                    format!("{value}|format_date('medium', locale=app.request.locale)"),
                ),
                Kind::DateTime => (
                    "is not null",
                    format!(
                        "{value}|format_datetime('medium', 'short', locale=app.request.locale)"
                    ),
                ),
                Kind::Enum => ("is not null", format!("{value}.value ?? {value}")),
                Kind::Int => ("is not null", value.clone()),
                _ => ("is not empty", value.clone()),
            };
            let name = &field.name;
            format!(
                "
                    {{% if {value} {condition} %}}
                        <dt class=\"col-sm-4\">{{{{ '{snippet}.fields.{name}'|trans|sw_sanitize }}}}</dt>
                        <dd class=\"col-sm-8\">{{{{ {output} }}}}</dd>
                    {{% endif %}}"
            )
        })
        .collect();
    if rows.is_empty() {
        return rows;
    }
    let entity = &target.spec.entity_name;
    format!(
        "\n\n            {{% block page_{entity}_detail_facts %}}\n                <dl class=\"row\">{rows}\n                </dl>\n            {{% endblock %}}"
    )
}

fn snippets(
    target: &Target,
    source: &str,
    path: &str,
    key: &str,
) -> impl Iterator<Item = GeneratedFile> {
    let title = plural(&humanize(target.class()));
    let (plugin, property) = key.split_once('.').unwrap_or((key, ""));
    let labels: serde_json::Map<String, serde_json::Value> = target
        .facts()
        .map(|field| (field.name.clone(), json!(humanize(&field.name))))
        .collect();
    let has_flag = target.facts().any(|field| field.kind == Kind::Bool);
    let name = format!("{}-{path}", snake_case(plugin).replace('_', "-"));
    [
        (
            "en-GB",
            [
                "Back to the overview",
                "There is nothing to see here yet.",
                "Next page",
                "Previous page",
                "Yes",
                "No",
            ],
        ),
        (
            "de-DE",
            [
                "Zurück zur Übersicht",
                "Hier gibt es noch nichts zu sehen.",
                "Nächste Seite",
                "Vorherige Seite",
                "Ja",
                "Nein",
            ],
        ),
    ]
    .map(|(locale, [back, empty, next, previous, yes, no])| {
        let mut texts = json!({
            "title": title,
            "back": back,
            "empty": empty,
            "next": next,
            "previous": previous,
        });
        if !labels.is_empty() {
            texts["fields"] = labels.clone().into();
        }
        if has_flag {
            texts["yes"] = yes.into();
            texts["no"] = no.into();
        }
        let content = json!({plugin: {property: texts}});
        generated(
            paths::join(&[
                source,
                "Resources",
                "snippet",
                &format!("{name}.{locale}.json"),
            ]),
            indented_sorted_json(&content) + "\n",
        )
    })
    .into_iter()
}
