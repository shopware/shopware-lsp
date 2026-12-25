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

- Using IDE built-in plugin system (**recommended**):

  <kbd>Settings/Preferences</kbd> > <kbd>Plugins</kbd> > <kbd>Marketplace</kbd> > <kbd>Search for "Shopware 6 Toolbox"</kbd> >
  <kbd>Install Plugin</kbd>
  
- Manually:

  Download the [latest release](https://github.com/shyim/shopware6-phpstorm-plugin/releases/latest) and install it manually using
  <kbd>Settings/Preferences</kbd> > <kbd>Plugins</kbd> > <kbd>⚙️</kbd> > <kbd>Install plugin from disk...</kbd>

### Pre-release updates

To receive pre-release builds, open <kbd>Settings/Preferences</kbd> > <kbd>Plugins</kbd> > <kbd>⚙️</kbd> >
<kbd>Manage Plugin Repositories...</kbd> and add:

```text
https://plugins.jetbrains.com/plugins/eap/17632
```

The EAP channel includes pre-releases and stable releases. Remove this repository to return to stable updates;
if you want to downgrade immediately, reinstall the plugin from the Marketplace.

## Publishing releases

The release workflow of this repository does not publish the plugin yet. To publish by hand, set
`PUBLISH_TOKEN`, `CERTIFICATE_CHAIN`, `PRIVATE_KEY`, and `PRIVATE_KEY_PASSWORD`, then sign and upload
each platform variant from this directory:

```sh
for target in mac-arm64 mac-x86_64 linux-arm64 linux-x86_64 windows-x86_64; do
  ./gradlew publishPlugin -PpluginVersion=0.2.1-eap.1 -PnativeTarget="$target"
done
```

The plugin has its own version, `pluginVersion` in `gradle.properties`. Versions with a pre-release suffix go
to the `eap` channel, others to `default` and `eap`. Override the channels with `-PpluginChannels=eap` or
`-PpluginChannels=default,eap`. Use a version once only.
See [JetBrains' custom release channel documentation](https://plugins.jetbrains.com/docs/marketplace/custom-release-channels.html).

## Shopware LSP

The plugin bundles Shopware LSP; it does not download executables when opening a project.
Marketplace releases contain the binary for your OS and architecture. When installing from disk,
choose the matching `mac-arm64`, `mac-x86_64`, `linux-arm64`, `linux-x86_64`, or `windows-x86_64` ZIP.

Use **Settings → Tools → Shopware LSP** for a custom executable or editor configuration, and the
**Language Services** widget for process status and restart. **New → New Shopware File…** opens the
scaffold catalog and entity designer.

See [integration, packaging, and development details](doc/lsp-integration.md).
