# Configuration

Projects work without configuration. To share settings with your team, commit
`.config/shopware-lsp.yaml`. Your editor, `check` and AI agents all read it.

- [Example](#example)
- [Where settings come from](#where-settings-come-from)
- [Diagnostics](#diagnostics)
- [Features and domains](#features-and-domains)
- [Indexing](#indexing)
- [Shopware](#shopware)
- [PHP](#php)
- [MCP tools](#mcp-tools)
- [Check defaults](#check-defaults)

## Example

```yaml
# yaml-language-server: $schema=https://raw.githubusercontent.com/shopware/shopware-lsp/main/crates/projectconfig/schema.json
version: 1

shopware:
  targetVersion: "6.7"

indexing:
  exclude:
    - "**/generated/**"

diagnostics:
  rules:
    php.arguments: error
  overrides:
    - files: [src/Generated/**]
      enabled: false

check:
  failOn: warning
```

The first line gives you completion and validation in editors with a YAML language
server. The [JSON schema](../crates/projectconfig/schema.json) lists every key.

In VS Code, **Shopware: Configure Language Server…** opens a searchable settings
page, and **Shopware: Open Configuration…** opens or creates the file.

Every setting you leave out keeps its default. Unknown settings and rule IDs are
errors. `shopware-lsp info --json` validates the file and prints the configuration
in effect.

## Where settings come from

Later entries win:

1. Built-in defaults
2. `.config/shopware-lsp.yaml` in the project root
3. `.config/shopware-lsp.yaml` in an extension, for files of that extension
4. Your editor's own settings
5. Command line flags such as `check --fail-on`

**Extensions** can have their own file, such as
`custom/plugins/FroshTools/.config/shopware-lsp.yaml`. Inside a project, only its
`diagnostics` settings count. Its paths are relative to the extension, so the same
file works when you open the extension on its own.

**Restarts:** diagnostics and features apply immediately. Changes to indexing,
domains, PHP extensions and Shopware settings need a restart of the language
server. VS Code asks you.

## Diagnostics

```yaml
diagnostics:
  inspections:
    shopware.admin.migration: false      # turn off a whole inspection
  rules:
    php.arguments: error                 # change the severity of one rule
    admin.component.unknown-instance-member: off
  overrides:
    - files: [custom/plugins/FroshTools/**]
      rules:
        php.arguments: off
    - files: [src/Generated/**]
      enabled: false                     # no diagnostics at all
```

| Key | Effect |
|---|---|
| `diagnostics.enabled` | Turns all diagnostics on or off |
| `diagnostics.inspections.<id>` | Turns an inspection on or off, with all its rules |
| `diagnostics.rules.<code>` | `off`, `hint`, `information`, `warning` or `error` |
| `diagnostics.overrides` | The same settings for some files. Later entries win |

The [inspection list](inspections.md) has all IDs and codes. To silence a single
line, use a [comment](diagnostics.md#ignoring-a-finding) instead.

### Third-party code

Files below `vendor`, `vendor-bin` and `node_modules` are indexed but report
nothing. To check a package you develop in place, enable it:

```yaml
diagnostics:
  overrides:
    - files: [vendor/acme/**]
      enabled: true
```

## Features and domains

**Features** are editor capabilities, such as hover or rename.

```yaml
features:
  codeLens: false
  phpParameterHints: false
```

| Group | Keys |
|---|---|
| Typing | `completion`, `signatureHelp`, `linkedEditing`, `formatting` |
| Navigation | `definition`, `typeDefinition`, `declaration`, `implementation`, `references`, `documentLinks`, `documentSymbols`, `workspaceSymbols`, `callHierarchy`, `typeHierarchy` |
| Information | `hover`, `codeLens`, `documentHighlights`, `semanticTokens`, `documentColors`, `foldingRanges`, `selectionRanges` |
| Inlay hints | `inlayHints` for all of them, or `phpParameterHints`, `phpReferenceHints` and `phpClosureParameterHints` |
| Changes | `codeActions`, `rename`, `fileRename`, `commands` |

**Domains** are areas of knowledge. Turning one off removes its completion,
navigation and diagnostics, and its index.

```yaml
domains:
  symfony.doctrine: false
```

| Group | Keys |
|---|---|
| Languages | `php`, `twig`, `scss` |
| Administration | `administration` |
| Symfony | `symfony` for all of them, or `symfony.services`, `symfony.routes`, `symfony.console`, `symfony.doctrine`, `symfony.assets`, `symfony.events`, `symfony.messenger`, `symfony.environment`, `symfony.configuration`, `symfony.serializer`, `symfony.validation`, `symfony.twigComponents` |
| Shopware | `shopware` for all of them, or `shopware.extensions`, `shopware.snippets`, `shopware.translations`, `shopware.featureFlags`, `shopware.systemConfig`, `shopware.theme`, `shopware.twigVersioning`, `shopware.dal`, `shopware.appScripts`, `shopware.migrations`, `shopware.entitySchema`, `shopware.store` |

A domain that needs another one is turned off with it. Without `php`, the parts of
Symfony and Twig that read PHP are off too.

## Indexing

```yaml
indexing:
  maxFileSizeMiB: 8
  exclude:
    - "**/generated/**"
    - custom/plugins/LegacyPlugin/**
```

- `exclude` takes patterns relative to the project root. They support `*`, `?`,
  `**`, `*.{php,twig}` and `[0-9]`, and use forward slashes. Absolute paths and
  `..` are rejected.
- An excluded file does not appear in project-wide results. When you open it,
  the features that need only that file still work.
- `maxFileSizeMiB` skips larger files. `shopware-lsp info --stats` lists them. `0`
  removes the limit.
- Linked directories are followed, including a linked `vendor` or plugin. Exclude
  them by their path inside the project. See
  [index discovery](internals/indexing.md#discovery) for the details.

## Shopware

```yaml
shopware:
  targetVersion: "6.7"
  smallEntities:
    add: [swag_shop_finder]
    remove: [country]
```

### Target version

Rules that depend on the Shopware version use the installed one. Set
`targetVersion` to check against another version, for example before an upgrade.

An extension may support several versions, such as
`"shopware/core": "~6.6.0 || ~6.7.0"` in its `composer.json`. A rule whose fix only
works from a certain version on then uses the oldest one. So migrations are not
suggested while you still support a version without the replacement. This affects:

- the upgrade migrations, and the `sw-*` to `mt-*` component migrations
- `admin.state.deprecated`, `admin.vue-i18n.tc-deprecated` (for `$tc()` with a
  count), `storefront.plugin-system.import` and `scss.variable.prefer-css-variable`

It applies to the project root when that is an extension, and to
`custom/plugins/*` and `custom/static-plugins/*`. An explicit `targetVersion` wins
over it for every file.

### Small entities

`shopware.php.repository.unbounded_search` reports a search without a limit. Tables
that stay small in every shop are left alone:

> `app`, `app_action_button`, `app_payment_method`, `country`, `currency`,
> `custom_field_set`, `customer_group`, `delivery_time`, `document_type`,
> `integration`, `language`, `locale`, `mail_template_type`, `number_range`,
> `number_range_type`, `payment_method`, `plugin`, `sales_channel`,
> `sales_channel_type`, `salutation`, `scheduled_task`, `shipping_method`,
> `snippet_set`, `state_machine`, `state_machine_state`, `tax`, `tax_provider`,
> `theme`, `unit`

Add your own with `add`, and take out built-in ones that are large in your shop
with `remove`. The entity is read from the type of the repository
(`EntityRepository<AppCollection>`) or the variable name (`$this->appRepository`).
A search whose entity is unknown is reported.

## PHP

```yaml
php:
  extensions: [redis]
  disabledExtensions: [imagick]
  declareOnOpeningTag: true
  lineWidth: 120
```

| Key | Effect |
|---|---|
| `extensions` | PHP extensions to know about, besides the `ext-*` packages in `composer.json` |
| `disabledExtensions` | Extensions your server lacks. Using them is reported as `php.extension`. Composer `config.platform` entries set to `false` count too |
| `declareOnOpeningTag` | Keeps `<?php declare(strict_types=1);` on one line when formatting, as Shopware does |
| `lineWidth` | The line length the formatter splits at. The default is 80 |

## MCP tools

```yaml
mcp:
  tools:
    shopware_apply_code_action: false
```

Every [tool](ai-agents.md#tools) is on by default. Unknown names are rejected.

## Check defaults

```yaml
check:
  severity: warning
  failOn: error
```

These are the defaults for `--severity` and `--fail-on` of
[`shopware-lsp check`](cli.md#checking-code). `failOn: off` never fails. The flags
win over the file.
