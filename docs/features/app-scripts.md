# App scripts

Shopware apps can run Twig scripts below `Resources/scripts/`. The server knows which data
and services each script gets, and checks calls against your manifest and entities.

- [What a script can use](#what-a-script-can-use)
- [Searching for data](#searching-for-data)
- [Writing data](#writing-data)
- [Permissions](#permissions)
- [Responses and routes](#responses-and-routes)
- [App configuration](#app-configuration)
- [Includes and macros](#includes-and-macros)
- [What is checked](#what-is-checked)

This page needs the `shopware.appScripts` [domain](../configuration.md#features-and-domains),
and `shopware.dal` for entity fields. Both are on by default.

## What a script can use

The folder of a script names its hook. In `product-page-loaded/main.twig`, completion, hover
and Go to Definition follow `hook.page.product` and `services.repository.search()` into the
installed Shopware.

- Only the services that the hook provides are offered. A service it does not provide is
  reported.
- In `store-api-*` scripts, the `response` and `cache_key` blocks each have their own hook
  and services.
- `debug.dump()` is known, and variables keep their types through `set`, `for` and `foreach`.
- App records in PHP can register another hook for a script through static `path`, `name`
  and `hook` entries.
- Your own `@var` comments win.

## Searching for data

```twig
{% set criteria = {
    filter: [{type: 'equals', field: 'manufacturer.name', value: 'Acme'}]
} %}
{% set result = services.repository.search('product', criteria) %}

{% for product in result.entities %}
    {{ product.productNumber }}
{% endfor %}
```

In the criteria of `search`, `ids` and `aggregate`, on `services.repository` and
`services.store`, the server offers:

- **Fields and associations**, one segment at a time. After `manufacturer.` you get the
  manufacturer's fields, including those of entity extensions. Hover and Go to Definition work
  on every segment.
- **Filter types, aggregation types and sort directions**, with the properties each of them
  needs.
- **Values** of enums, choices and booleans. For `aiOrigin` on media, it offers
  `ai_generated` and `ai_modified`.

The results are typed. `result.entities` contains products, and `.first()` returns one.

**Aggregations:** `result.get('')` completes the names from your criteria, and the buckets
have their type. Find References and Rename connect the name with its lookups in the
script.

The entity name must be a literal. A hash that is used for different entities gets no
suggestions.

**Shopware 6.8:** `result.first` on a search result is deprecated. A quick fix changes it to
`result.entities.first`. This also works for `elements`, `ids`, `count`, `get(id)` and
`map(…)`. Writes, and calls that return a new search result such as `slice()`, are left for
you to review.

## Writing data

```twig
{% do services.writer.upsert('product', [
    {id: productId, active: true, manufacturer: {name: label}}
]) %}
```

- Completion offers the fields of the entity, missing required ones first, and those of your
  app's own `Resources/entities.xml`.
- After the colon you get suitable values: `true` and `false`, enum values, `{}` for a
  to-one and `[{}]` for a to-many association.
- **Insert missing required fields** adds the keys. In VS Code, press Tab to fill them in.
- Rows are followed through local variables, nested associations and `sync()` operations.

## Permissions

The server compares what a script does with the `manifest.xml` of its app, and a quick fix
adds what is missing.

- **Reading:** a filter on `manufacturer.name` needs read access to `product_manufacturer`
  as well as `product`. Entities that the app declares itself need no permission.
- **Writing:** `delete()` needs delete permission. `upsert()` is reported when the app may
  neither create nor update. Choose the permission that the app needs.
- **Configuration:** `services.config.get()` needs read access to `system_config`.
  `services.config.app()` does not.

## Responses and routes

- `services.response.redirect('frontend.detail.page', {productId: id})` completes route
  names and parameters, and reports missing routes.
- `services.response.render('@Demo/storefront/card.html.twig', {…})` completes templates and
  reports missing ones. The values you pass type the variables of that template.
- A response that is created but never passed to `hook.setResponse()` is reported. A quick
  fix adds the call.

## App configuration

`services.config.app('enabled')` completes the keys of your app's
`Resources/config/config.xml`. Hover shows the field, and an unknown key is reported. This
also needs the `shopware.systemConfig` domain.

## Includes and macros

`{% import 'include/helpers.twig' as helpers %}` is resolved inside the app's own
`Resources/scripts/include/` folder, so that helpers of different apps are not mixed up. Both
`macro` and `sw_macro_function` work. When a macro returns a value on every path, the call has
its type.

## What is checked

| Rule | Reports |
|---|---|
| `app_script.unknown-entity` | An entity that does not exist |
| `app_script.unknown-field` | A field or association in the criteria that does not exist |
| `app_script.deprecated-field` | A field or association in the criteria that Shopware will remove |
| `app_script.missing-criteria-property` | A filter or aggregation without a property it needs |
| `app_script.invalid-filter-type`, `app_script.invalid-filter-operator`, `app_script.invalid-sort-direction` | An unknown filter type, operator or sort direction |
| `app_script.invalid-filter-value` | A value that the filter type cannot use |
| `app_script.invalid-filter-choice` | A value that is not one of the field's choices |
| `app_script.invalid-aggregation-type`, `app_script.invalid-aggregation-value` | An unknown aggregation or a wrong property |
| `app_script.unknown-aggregation-result` | A lookup of an aggregation that the criteria do not contain |
| `app_script.unknown-writer-field` | A field that does not exist in a written row |
| `app_script.missing-required-field` | A new record without a required field |
| `app_script.invalid-writer-payload` | A payload that is not a list of rows |
| `app_script.invalid-writer-value`, `app_script.invalid-writer-choice` | A value of the wrong type, or not one of the choices |
| `app_script.invalid-sync-operation` | A `sync()` operation without a valid `entity`, `action` or `payload` |
| `app_script.missing-delete-key`, `app_script.invalid-delete-field` | A delete row without its primary key, or with other fields |
| `app_script.permission-missing`, `app_script.write-permission-missing` | A permission that is missing in the manifest |
| `app_script.service-unavailable` | A service that the hook does not provide |
| `app_script.response-unused` | A response that is never set |
| `app_script.unknown-config-key` | An unknown key of the app's configuration |

The [inspection list](../inspections.md) explains each of them. Dynamic names, computed
values and ambiguous variables are skipped, so a script without findings is not proven
correct. A quick fix for a typo is offered only when one spelling stands out.
