# Shopware 6 Toolbox

[![Version](https://img.shields.io/jetbrains/plugin/v/17632.svg)](https://plugins.jetbrains.com/plugin/17632)
[![Downloads](https://img.shields.io/jetbrains/plugin/d/17632.svg)](https://plugins.jetbrains.com/plugin/17632)

<!-- Plugin description -->
Shopware 6 Toolbox integrates [Shopware LSP](https://github.com/shopware/shopware-lsp) into PhpStorm 2026.2.
It adds Shopware and Symfony completion, navigation, diagnostics, code actions, inlays, and code lenses while
PhpStorm handles base PHP, Twig, JavaScript, and other language editing.

Create Shopware/Symfony files through a server-provided scaffold catalog, or use the entity designer to
preview and apply DAL definitions, associations, extensions, migrations, and snapshots. The Shopware
project wizard, live templates, and file templates are also included.
<!-- Plugin description end -->

## Installation

The versions with the language server come from the plugin's EAP channel:

1. Open <kbd>Settings</kbd> > <kbd>Plugins</kbd> > <kbd>⚙️</kbd> > <kbd>Manage Plugin Repositories...</kbd>.
2. Add this URL:

   ```text
   https://plugins.jetbrains.com/plugins/eap/17632
   ```

3. In the <kbd>Marketplace</kbd> tab, search for **Shopware 6 Toolbox** and install or update it.

The plugin contains the server and downloads nothing when you open a project.

Remove the URL to return to stable updates. To go back immediately, reinstall the plugin from the
Marketplace.

### Installing from a file

Download the ZIP for your system from the
[plugin page](https://plugins.jetbrains.com/plugin/17632/versions) (`mac-arm64`, `mac-x86_64`, `linux-arm64`,
`linux-x86_64` or `windows-x86_64`). Then select <kbd>Settings</kbd> > <kbd>Plugins</kbd> > <kbd>⚙️</kbd> >
<kbd>Install plugin from disk...</kbd>.

## Using it

| You want to | Go to |
|---|---|
| Create a file or an entity | <kbd>New</kbd> > <kbd>New Shopware File…</kbd> |
| Use another server or change its options | <kbd>Settings</kbd> > <kbd>Tools</kbd> > <kbd>Shopware LSP</kbd> |
| See the status of the server or restart it | The **Language Services** widget |
| Share settings with your team | [`.config/shopware-lsp.yaml`](../../docs/configuration.md) |

The [feature pages](../../docs/README.md#features) describe what the server adds. PhpStorm's own PHP support stays
in place, so the general [PHP](../../docs/features/php.md) features come from PhpStorm.

## For contributors

- [Integration, packaging and development](doc/lsp-integration.md)
- [Contract between the server and the plugin](../../docs/phpstorm-integration.md)

### Publishing releases

Every server tag (`X.Y.Z`) automatically triggers `.github/workflows/release.yml`, which bundles the newly built
server binaries from that tag's VSIX packages, runs tests and the plugin verifier, signs all five platform
variants as `<tag>-eap`, and publishes them to the JetBrains Marketplace `eap` channel (using the `preview` GitHub
environment).

If one platform fails, re-run only the failed jobs: the Marketplace rejects a variant it already has.

The `phpstorm-publish` job needs the secrets `PUBLISH_TOKEN`, `CERTIFICATE_CHAIN`, `PRIVATE_KEY`, and
`PRIVATE_KEY_PASSWORD` on the `preview` environment. With the same environment variables,
`./gradlew publishPlugin -PnativeTarget=mac-arm64` publishes one variant to `eap` by hand.
See JetBrains' documentation on [plugin signing](https://plugins.jetbrains.com/docs/intellij/plugin-signing.html) and
[custom release channels](https://plugins.jetbrains.com/docs/marketplace/custom-release-channels.html).
