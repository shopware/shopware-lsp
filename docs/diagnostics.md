# Diagnostics

Shopware Language Server reports problems while you type, on the command line and to
AI agents. The [inspection list](inspections.md) explains every code: how to fix it,
what it leaves alone and its default severity.

- [Applying fixes](#applying-fixes)
- [Ignoring a finding](#ignoring-a-finding)
- [Changing severities](#changing-severities)
- [Store review checks](#store-review-checks)
- [Good to know](#good-to-know)

## Applying fixes

Many findings have a quick fix in the editor's lightbulb menu. When a file has
several problems with the same fix, the menu also offers **Fix all N '…' problems in
this file**.

To fix a whole project, use the command line:

```bash
shopware-lsp check --fix src
```

## Ignoring a finding

The quick fix menu can ignore a rule, or all Shopware diagnostics, for a file, a
directory, an extension or the workspace. For a single line, write a comment with the
code:

| File | Comment |
|---|---|
| PHP | `// @noinspection shopware.php.superglobal` or `// @phpstan-ignore shopware.php.superglobal` |
| Twig | `{# @noinspection twig.macro.missing #}` |
| YAML | `# @noinspection symfony.service.missing` |
| XML | `<!-- @noinspection symfony.service.missing -->` |
| JavaScript, TypeScript, SCSS | `// @noinspection admin.component.not-found` |

- A comment on a line with code applies to that line. On a line of its own, it applies
  to the next line with code.
- List several codes with spaces or commas between them.
- Without a code, or with `*` or `all`, `@noinspection` ignores everything on the line.
- PHP also accepts `@phpstan-ignore-line` and `@phpstan-ignore-next-line`, and
  PhpStorm's names for the matching PHP inspections, such as
  `PhpUnusedAliasInspection`.

To accept all existing findings at once, use a [baseline](cli.md#baselines).

## Changing severities

Set the severity of a rule, or turn it off, in `.config/shopware-lsp.yaml`:

```yaml
diagnostics:
  rules:
    php.unusedImport: warning
    twig.versioning.comment_missing: warning   # off by default
```

See [Configuration](configuration.md#diagnostics) for directories, extensions and whole
inspections.

## Store review checks

The server knows patterns that are often rejected in Store reviews. See
[Store review rules](store-review-rules.md) for the list and for the review skills for
AI agents.

The checks of an extension's metadata are opt-in. They cover `composer.json`, the app
manifest, `theme.json`, the icon and the files an extension may ship. Enable them in
the extension's `.config/shopware-extension.yml`:

```yaml
validation:
  store_compliance: true
```

Like shopware-cli, the server also reads `.shopware-extension.yml` and
`.shopware-extension.yaml`. It uses the first file that exists.

## Good to know

- **Whole-project problems** in files that are not open, such as a route defined
  twice, appear in editors that support workspace diagnostics. VS Code does.
- **Fast results come first.** Slow inspections are added when they finish. One that
  takes longer than 200 ms is logged.
- **Comparisons with other tools:** [Shopware Rector](shopware-rector-parity.md),
  [phpstan-shopware](phpstan-shopware-parity.md) and [TwigStan](twigstan-parity.md).
- **Renamed inspections:** `shopware.admin` and `shopware.migration` were split. Use
  `shopware.admin.component`, `.component_api`, `.member`, `.module`,
  `.block_override` and `.migration`, and `shopware.migration.api`, `.signature` and
  `.behavior`. The old IDs are rejected in `diagnostics.inspections`. The codes did
  not change.
