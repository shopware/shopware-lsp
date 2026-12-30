# Twig

The server understands Storefront templates, Symfony templates and Shopware's own tags,
and connects them with your PHP code.

- [Templates and blocks](#templates-and-blocks)
- [Block versioning](#block-versioning)
- [Typed variables](#typed-variables)
- [Including templates](#including-templates)
- [CMS elements and blocks](#cms-elements-and-blocks)
- [Struct extensions](#struct-extensions)
- [Components](#components)
- [Functions, filters, tests and tags](#functions-filters-tests-and-tags)
- [Icons](#icons)
- [Documentation comments](#documentation-comments)
- [Highlighting](#highlighting)

Related pages: [app scripts](app-scripts.md), [formatting](formatting.md#twig),
[snippets](snippets-and-config.md), [routes](symfony.md#routes),
[assets](symfony.md#assets) and the
[markup rules](../twig-markup-rules.md) for Storefront templates.

## Templates and blocks

**Template paths** complete in `extends`, `include`, `embed`, `sw_extends`, `sw_include`,
`form_theme` and in PHP calls such as `renderStorefront()` and `#[Template]`. Go to
Definition opens the template, and Find References shows every use in Twig and PHP.

- `sw_extends` and `sw_include` look through all bundles, as Shopware does. The bundle name
  in the path does not matter. Ordinary Twig tags use the exact namespace.
- A missing template is reported. Quick fixes correct a typo or create the file.
- Moving or renaming a template in the editor updates its references. Computed paths are
  left alone.
- For a computed include such as `'section-' ~ section.type ~ '.html.twig'`, hover and
  navigation show the templates that can match.

**Blocks** complete with the names of the parent templates. Go to Definition leads to the
parent block. `renderBlock()` and `renderBlockView()` calls in PHP know them too.

**Code lenses** link a template with the controllers and routes that render it, the
templates that include or extend it, and
[other extensions that override the same block](extension-points.md#which-extensions-change-the-same-block).

**Commands** in VS Code:

| Command | Shows |
|---|---|
| **Shopware: Extend Twig Block** | Creates a block override in an extension |
| **Symfony: Analyze Twig Template Usages…** | Controllers, routes, includes and components using a template |
| **Symfony: Analyze Twig Template Variables…** | The variables of a template with their types and members |
| **Symfony: Browse Current Twig Variables…** | The variables of the open template, to insert as output, condition or loop. The `Variables (N)` hint at the top opens it too |

## Block versioning

When you override a block, Shopware may later change the original. A version comment records
which original your override is based on:

```twig
{# shopware-block: hash@version #}
{% block page_product_detail %}
```

The server then follows the whole `sw_extends` chain, across Shopware, vendor packages,
themes and your extensions, and tells you when:

- the original block changed since your version
- the original block is deprecated or was removed
- your override is an exact copy of the parent. A quick fix replaces it with `{{ parent() }}`

Hover shows the original's path, package version and status. Quick fixes add or update the
comment, and **Shopware: Show Twig Block Difference** shows what changed in Shopware.
Nothing is reported while a dependency is missing.

Missing comments are not reported by default. If your team uses them, turn the rule on:

```yaml
diagnostics:
  rules:
    twig.versioning.comment_missing: warning
```

Set `domains.shopware.twigVersioning: false` to turn the whole feature off.

## Typed variables

The server knows the types of template variables, so `product.` completes the members of the
entity. Hover shows the type, and Go to Definition opens the PHP property or getter.

Types come from:

- controllers and other PHP code that renders the template
- templates that include this one, up to three levels and eight callers
- `{% types %}` declarations and `{# @var product \App\Product #}` comments
- `for` loops over typed PHP collections, `set`, and literal hashes and lists
- PHP globals, and properties of components

For an entity, `product.translated.` completes the translated fields.

### Finding out where a value comes from

Hover on a variable or member and read **Origin**. For `section.backgroundColor` it links to
the getter, the loop that binds `section` and the declaration of `cmsPage`. **Possible
callers** lists the PHP code and templates that can supply the value. A hover shows up to 16
steps.

### Conditions

Conditions narrow a type inside `if`, `elseif`, `else`, ternaries and the right side of `and`
and `or`. `item is instanceof('App\\Product')` selects the class. A variable can be defined
and still be null, so use `item is defined and item is not null` to check both.

### Declaring types

Use Twig's own tag for the inputs of a template:

```twig
{% types { title: 'string', count?: 'int' } %}
```

The refactoring **Generate Twig types from callers** writes this for you, from the PHP code
and templates that use the current template. Existing declarations are kept. An input that
some callers omit becomes optional. It appears only when it can find new types, and is
skipped for templates with more than eight Twig callers.

### What is reported

- A member that does not exist, and deprecated members, functions, filters and tags.
- A PHP method that is called with missing or unsuitable arguments, also when the call is
  implicit as in `product.price`.
- With the opt-in strict rules, access on null and on undefined variables. See
  [the comparison with TwigStan](../twigstan-parity.md).

Nothing is reported for unknown types, dynamic members, arrays and classes with magic
methods.

### Rename and references

Rename and Find References work for local variables, respecting nested loops, and for PHP
members. Renaming `section.backgroundColor` to `backgroundTint` renames the getter to
`getBackgroundTint` and updates other templates. Renaming `color` in the shorthand `{color}`
gives `{color: accent}`, so the key stays the same.

## Including templates

When the included template declares its inputs with `{% types %}`, the server checks the
values you pass in `include`, `sw_include`, `embed` and `include()`:

```twig
{# card.html.twig declares { title: 'string', count?: 'int' } #}
{% sw_include 'card.html.twig' with {titel: name, count: '2'} only %}
```

| Rule | Reports | Quick fix |
|---|---|---|
| `twig.include.typo` | `titel` is probably `title` | Rename the key |
| `twig.include.type` | `'2'` is not an `int` | Pass `2` |
| `twig.include.missing` | A required input is missing, in calls with `only` | Pass a variable of the same name |

Completion lists required inputs first, then optional ones, and suggests variables of the
right type as values. Dynamic maps are skipped.

## CMS elements and blocks

In `storefront/element/cms-element-<type>.html.twig`, `element` is a CMS slot:

- `element.data` has the type that the element's data resolver sets. Resolvers of plugins
  work too. In the product box, `element.data.product` is a product.
- `element.config`, `element.translated.config` and `element.fieldConfig.elements` complete
  the keys of `defaultConfig` from `registerCmsElement`. Hover shows the default, and Go to
  Definition opens the JavaScript or TypeScript declaration.

In `storefront/block/cms-block-<name>.html.twig`, `block.slots.getSlot('left')` completes the
slot names from `registerCmsBlock`. The default element of the slot then guides completion
of `element.data` and of the included template. Merchants can choose another element, so
other templates stay available.

Inside `{% if element.type == 'image' %}`, the image element is used instead.

The parts that come from the Administration need the `administration` domain.

## Struct extensions

PHP code and app scripts can add data to a page:

```twig
{% do hook.page.addArrayExtension('myCategory', {categoryName: category.name}) %}
```

In Storefront templates, `page.getExtension('')` and `page.extensions.` complete the name,
and `page.getExtension('myCategory').` completes `categoryName`. Go to Definition opens the
call that adds it, and hover lists all of them. `addExtension()` and `addExtensions()` work
too, in Twig and in PHP. Computed names are skipped.

## Components

Symfony UX Twig and Live Components are found from their PHP classes, anonymous templates,
the Symfony configuration and the compiled container. In Shopware plugins, templates below
`Resources/views/components/` are found without a warmed cache.

- **Names and props** complete in all three forms: `<twig:Example:Card title="…" />`,
  `component('Example:Card', {…})` and `{% component 'Example:Card' with {…} %}`.
- **Prop checks** report a missing required prop, a wrong type and a typo
  (`twig.component.prop.missing`, `.type` and `.typo`). For `{% props label, active = false %}`,
  `label` is required. With `{# @prop active bool #}`, the server suggests
  `:active="false"` instead of `active="false"`. Dynamic maps and components with a
  `PreMount` hook are skipped.
- **Live actions** and their arguments, and **live events** between `emit()`, `live#emit`
  and `#[LiveListener]`, complete, navigate and are checked.
- **Macros**: an invalid `_self` import and mixing both component syntaxes are reported.

**Symfony: Browse Twig Components…** lists all components with their props, blocks and
usages.

## Functions, filters, tests and tags

Everything that your PHP extensions register completes and leads to its PHP code. This
covers extension classes, the `#[AsTwigFunction]`, `#[AsTwigFilter]` and `#[AsTwigTest]`
attributes, custom tags and custom operators. Find References works from both sides.

- `constant()`, `enum()` and `enum_cases()` complete PHP names. A missing or wrong enum is
  reported.
- `controller()` completes controller classes and actions.
- A refactoring moves `TwigFunction`, `TwigFilter` and `TwigTest` registrations to
  attributes.

**Symfony: Browse Twig Extensions…** lists all of them.

## Icons

`sw_icon` completes icon names and packs. Hover shows the icon. A missing icon is reported.

## Documentation comments

- `{# @var product \App\Product #}` types a variable. The type may come first, and the name
  may start with `$`.
- `{# @see … #}` links to a PHP class or method, a template or a file.
- `{## … #}` and `## …` (Twig 3.29) document blocks, macros, variables and types. Hover,
  completion and signature help show them.

## Highlighting

Semantic highlighting separates local variables from template inputs (`parameter`). It also
marks PHP members with the `phpMember` modifier and CMS configuration keys with
`cmsConfig`. In VS Code, choose colors with `property.phpMember:twig` and
`property.cmsConfig:twig` in the `rules` of `editor.semanticTokenColorCustomizations`.
