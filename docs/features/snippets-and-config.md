# Snippets, configuration and feature flags

These keys are plain strings in your code. The server connects each with its definition.

| Key | Where it completes | Go to Definition opens |
|---|---|---|
| Storefront snippet | `{{ 'key'\|trans }}`, `$this->trans('key')` | Every language file |
| Administration snippet | `$t('key')` in templates, `this.$t('key')`, `Shopware.Snippet.t()`, and `title`, `description` and `label` of modules | Every language file |
| System configuration | `config()` in Twig and `SystemConfigService` calls in PHP | The field in `config.xml` |
| Theme configuration | `theme_config()` in Twig, `$variables` in SCSS | The field in `theme.json` |
| Feature flag | `feature()` in Twig, `Feature::isActive()` in PHP, SCSS | The definition of the flag |

## Snippets

**Hover** shows the translations in every language.

**Missing keys** are reported in Twig, JavaScript and TypeScript. The quick fix creates the
snippet.

**Extracting text.** Select a text and choose **Shopware: Create Snippet from Selection**.
**Shopware: Insert Snippet** inserts an existing one.

**Keeping languages complete.** Each language file is compared with the main one beside it
(`en.json`, or else `en-GB.json`). Missing keys, unknown keys and values of another type are
reported.

- **Add all missing snippets from …** fills the current file from the main one.
- **Add missing snippets to …**, on the main file, fills all other languages at once.

New keys keep the order and nesting of the main file, with its text as the value to
translate.

Symfony's own catalogs are described under
[Translations](symfony.md#translations).

## System configuration

Completion works in `get()`, `getInt()`, `getString()`, `getFloat()`, `getBool()`, `set()` and
`getDomain()`. Scripts of apps have
[their own lookup](app-scripts.md#app-configuration).

## Theme configuration

See [SCSS and themes](scss-and-themes.md).
