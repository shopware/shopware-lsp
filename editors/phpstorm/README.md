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

Every server tag (`X.Y.Z`) automatically triggers `.github/workflows/release.yml`, which bundles the newly built
server binaries from that tag's VSIX packages, runs tests and the plugin verifier, signs all five platform
variants as `<tag>-eap`, and publishes them to the JetBrains Marketplace `eap` channel (using the `preview` GitHub
environment).

All automated publications target the `eap` channel (`-PpluginChannels=eap`) and use the `preview` GitHub
environment. If one platform fails, re-run only the failed jobs: the Marketplace rejects a variant it already has.

The `phpstorm-publish` job needs the secrets `PUBLISH_TOKEN`, `CERTIFICATE_CHAIN`, `PRIVATE_KEY`, and
`PRIVATE_KEY_PASSWORD` on the `preview` environment. With the same environment variables,
`./gradlew publishPlugin -PnativeTarget=mac-arm64` publishes one variant to `eap` by hand.
See JetBrains' documentation on [plugin signing](https://plugins.jetbrains.com/docs/intellij/plugin-signing.html) and
[custom release channels](https://plugins.jetbrains.com/docs/marketplace/custom-release-channels.html).

## Shopware LSP

The plugin bundles Shopware LSP; it does not download executables when opening a project.
Marketplace releases contain the binary for your OS and architecture. When installing from disk,
choose the matching `mac-arm64`, `mac-x86_64`, `linux-arm64`, `linux-x86_64`, or `windows-x86_64` ZIP.

Use **Settings → Tools → Shopware LSP** for a custom executable or editor configuration, and the
**Language Services** widget for process status and restart. **New → New Shopware File…** opens the
scaffold catalog and entity designer.

See [integration, packaging, and development details](doc/lsp-integration.md).
