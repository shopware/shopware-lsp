<p align="center">
  <img src="editors/vscode/icon.png" alt="Shopware Language Server" width="112" height="112">
</p>

<h1 align="center">Shopware Language Server</h1>

<p align="center">
  <strong>Your editor finally understands Shopware and Symfony.</strong><br>
  Completion, navigation, diagnostics and refactoring across PHP, Twig, XML, YAML, JavaScript and SCSS.
</p>

<p align="center">
  <a href="https://marketplace.visualstudio.com/items?itemName=shopware.shopware-lsp"><img src="https://img.shields.io/visual-studio-marketplace/v/shopware.shopware-lsp?label=VS%20Code%20Marketplace" alt="Visual Studio Marketplace"></a>
  <a href="https://open-vsx.org/extension/shopware/shopware-lsp"><img src="https://img.shields.io/open-vsx/v/shopware/shopware-lsp?label=Open%20VSX" alt="Open VSX"></a>
  <a href="https://github.com/shopware/shopware-lsp/releases"><img src="https://img.shields.io/github/v/release/shopware/shopware-lsp" alt="GitHub release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/shopware/shopware-lsp" alt="License"></a>
  <a href="https://app.codspeed.io/shopware/shopware-lsp?utm_source=badge"><img src="https://img.shields.io/endpoint?url=https://codspeed.io/badge.json" alt="CodSpeed"></a>
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#what-you-get">Features</a> ·
  <a href="#check-your-code-in-ci">CI</a> ·
  <a href="#connect-your-ai-agent">AI agents</a> ·
  <a href="docs/README.md">Documentation</a>
</p>

---

A Shopware project is held together by strings: service IDs, route names,
template paths, snippet keys, entity names, component names. Ordinary PHP
tooling sees a string. Shopware Language Server sees what it points to.

- **One click from name to code.** Jump from a route name to its controller,
  from a snippet key to every translation, from a Twig block to the template
  it overrides.
- **Mistakes found while you type.** Missing services, unknown snippets,
  outdated Twig blocks, deprecated APIs and wrong arguments, with a quick fix
  where one is safe.
- **Upgrades without surprises.** Version-aware checks report what will break
  in the next Shopware or Symfony version.
- **The same answers everywhere.** Your editor, the command line, CI and your
  AI agent share one analysis.
- **Fast, local and open source.** Written in Rust. Analysis runs on your
  machine, and your code is not uploaded.

> [!WARNING]
> Shopware Language Server is experimental. Features may change, and you may
> find bugs or incomplete results. This page describes the current state of the
> repository, which can be ahead of the latest release.

## Install

| Editor | How |
|---|---|
| **VS Code** | Install [Shopware Language Server](https://marketplace.visualstudio.com/items?itemName=shopware.shopware-lsp) from the Marketplace, or from [Open VSX](https://open-vsx.org/extension/shopware/shopware-lsp) for VSCodium |
| **PhpStorm** | Add the plugin repository for previews and install the Shopware plugin. [Steps](docs/installation.md#phpstorm) |
| **Zed** | Install `editors/zed` as a dev extension. [Steps](docs/installation.md#zed) |
| **Neovim and others** | Connect any LSP client to the binary. [Steps](docs/installation.md#other-editors) |
| **Command line** | Run `npx @shopware-ag/shopware-lsp version`. [More options](docs/installation.md#command-line) |

Open a Shopware or Symfony project and wait for the first index to finish. You
need no configuration.

### Try it

1. Put the cursor on a route name in Twig `path()` or PHP `generateUrl()` and use
   **Go to Definition**.
2. Complete a service ID or a constructor argument in a service configuration file.
3. Complete a snippet key, a template path or the members of a variable in Twig.
4. In VS Code, run **Symfony: Browse Routes…** or **Shopware: New File…** from the
   command palette.

## What you get

| Area | Highlights |
|---|---|
| [**Extending Shopware**](docs/features/extension-points.md) | "How do I change this?" lists the extensions, events and decorators for any route or service and writes the code. "What runs here?" shows listeners, tagged services and decorators in order |
| [**Twig**](docs/features/twig.md) | Templates, blocks, typed variables, components and icons. Tells you when a block you override changed in Shopware |
| [**App scripts**](docs/features/app-scripts.md) | Hooks, services, criteria and writes, checked against your manifest |
| [**Administration**](docs/features/administration.md) | Props, slots, events, methods, modules, permissions and stores of all components, with fixes for upgrades |
| [**Entities**](docs/features/dal.md) | Field paths in criteria, required fields, and a visual designer that writes definitions and migrations |
| [**Symfony**](docs/features/symfony.md) | Services, routes, configuration, Messenger, translations, environment variables and assets |
| [**PHP**](docs/features/php.md) | Type inference, references, rename, refactoring, moving classes and PHPUnit navigation |
| [**SCSS and themes**](docs/features/scss-and-themes.md) | Variables with color swatches, mixins, functions, imports and `theme.json` |
| [**Snippets and configuration**](docs/features/snippets-and-config.md) | Snippet keys in all languages, system configuration and feature flags |
| [**Formatting**](docs/features/formatting.md) | PHP, Twig, JavaScript, TypeScript, CSS, SCSS and JSON |
| [**Generators**](docs/features/symfony.md#creating-files) | Controllers, commands, tests and Shopware files, or a whole [Administration module](docs/admin-modules.md) from a few lines of YAML |

The [inspection list](docs/inspections.md) has everything that is checked.

## Check your code in CI

`check` reports what your editor reports, and fails on errors:

```bash
shopware-lsp check src
shopware-lsp check --fix src
```

In GitHub Actions, findings appear on the lines of the pull request. GitLab gets a
Code Quality report. If your project already has findings, a
[baseline](docs/cli.md#baselines) hides them, so that only new ones fail.

- [Checking extensions in CI](docs/ci.md): complete pipelines for GitHub, GitLab and
  Bitbucket
- [Command line](docs/cli.md): `check`, `format` and all other commands

## Connect your AI agent

Your coding agent gets the same knowledge through the Model Context Protocol:
diagnostics, navigation, entities, components, code actions and generators.

VS Code and Zed set it up for you. For other clients:

```json
{
  "mcpServers": {
    "shopware": {
      "command": "/absolute/path/to/shopware-lsp",
      "args": ["--root", "/absolute/path/to/project", "mcp"]
    }
  }
}
```

It also ships guides for agents. Try: *"Use `shopware-store-review` for an initial
review of `custom/plugins/Example`."* See [AI agents](docs/ai-agents.md) for all tools
and skills.

## Configure

Share settings with your team in `.config/shopware-lsp.yaml`:

```yaml
version: 1
shopware:
  targetVersion: "6.7"
diagnostics:
  overrides:
    - files: [src/Generated/**]
      enabled: false
```

You can change severities, exclude files and turn features off. See
[Configuration](docs/configuration.md). In VS Code, **Shopware: Configure Language
Server…** opens a settings page.

## Contributing

Bug reports and pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) to
build and test the server, and the
[contributor documentation](docs/README.md#for-contributors) to learn how it works.

## License

[MIT](LICENSE)
