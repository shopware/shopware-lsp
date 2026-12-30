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
  <a href="#command-line-and-ci">CLI and CI</a> ·
  <a href="#mcp-and-ai-clients">AI clients</a> ·
  <a href="docs/reference.md">Reference</a>
</p>

---

A Shopware project is held together by strings: service IDs, route names,
template paths, snippet keys, config keys, entity names, component names.
Ordinary PHP tooling sees a string. Shopware Language Server sees what it
points to.

It indexes the whole application, across every language, and keeps that
picture current while you type. The same analysis then runs in your editor,
on the command line, in CI, and inside your AI coding agent.

- **One click from name to code.** Jump from a route name to its controller,
  from a snippet key to every translation, from a Twig block to the template
  it overrides.
- **Mistakes found while you type.** Missing services, unknown snippets,
  outdated Twig blocks, deprecated APIs and wrong arguments, each with a
  quick fix where one is safe.
- **Upgrades without surprises.** Version-aware checks for Shopware and
  Symfony report what will break before you run the code.
- **Fast and local.** Written in Rust, with its own parsers for every
  language. Nothing leaves your machine; the index lives in a local SQLite
  cache.
- **Open source.** MIT licensed.

> [!WARNING]
> Shopware Language Server is experimental. Features and editor integrations
> may change, and you may encounter bugs or incomplete results. This
> repository may also be ahead of the latest release: install a preview build
> to try what has not reached the stable channel yet.

## Install

| Editor | How |
|---|---|
| **VS Code** | Install [Shopware Language Server](https://marketplace.visualstudio.com/items?itemName=shopware.shopware-lsp) from the Marketplace, or from [Open VSX](https://open-vsx.org/extension/shopware/shopware-lsp) for VSCodium. The server is bundled. |
| **PhpStorm** | Add the Shopware plugin's EAP repository and update the plugin. [Setup steps](docs/installation.md#phpstorm) |
| **Zed** | Install `editors/zed` as a dev extension. [Setup steps](docs/installation.md#zed) |
| **Neovim and others** | Point any LSP client at the standalone binary. [Setup steps](docs/installation.md#other-editors-and-standalone-use) |

Open a Shopware or Symfony project and let the first index finish. No
configuration is needed.

To try the standalone CLI with Node.js 22 or newer, run
`npx @shopware-ag/shopware-lsp version`.
See [standalone installation](docs/installation.md#other-editors-and-standalone-use)
for supported platforms and global installation.

## Try it in five minutes

1. Put the cursor on a route name in Twig `path()` or PHP `generateUrl()` and
   use **Go to Definition**.
2. Open a service configuration file and complete a service ID, tag, class,
   parameter or constructor argument.
3. Open a Twig template and complete a template path, snippet key, component,
   route, asset or the members of a typed variable.
4. Run **Symfony: Browse Routes...** or **Symfony: Locate Service...** from
   the command palette.
5. Run **Shopware: New File...** to preview a framework-aware scaffold.

## What you get

### Shopware

- **Snippets**: completion, hover, navigation and missing-key diagnostics for
  Storefront and Administration, with actions to create a key or extract a
  text into one.
- **Twig**: templates, blocks, routes, icons, theme configuration, system
  configuration and feature flags.
- **Twig block versioning** that follows inheritance across Shopware core,
  vendor packages, themes and your extensions, and tells you when an
  overridden block changed upstream or no longer exists.
- **Administration**: components, props, slots, events, methods, computed
  properties and extension blocks.
- **Data Abstraction Layer**: completion, navigation, type inference,
  diagnostics and migrations, plus a visual entity designer for definitions,
  mappings and extensions.
- **Extensions**: App Scripts, migrations and opt-in Store review checks for
  the metadata an extension ships.

### Symfony

- **Services**: IDs, aliases, parameters, tags, autowiring, decorators and
  factories across PHP, XML and YAML.
- **Routes**: controllers, parameters, imports and URLs across PHP, Twig,
  XML, YAML, JavaScript and TypeScript.
- **Doctrine DBAL**: tables and columns backed by the DAL definitions, join
  aliases and custom types.
- **The rest of the framework**: console commands, Messenger, events and
  listeners, validation, Serializer, assets, environment variables and bundle
  configuration.
- **Symfony UX**: Twig and Live Component props, actions, events, listeners
  and blocks.

### PHP and Twig

- **A full PHP engine**: symbols, inheritance, traits, PHPDoc generics and
  flow-sensitive type inference behind completion, hover, definitions,
  type definitions, declarations, references, call hierarchy, signature help,
  rename and diagnostics.
- **PHP argument hints** show parameter names and mark arguments passed by
  reference with `&`. Disable either in the workspace configuration with
  `features.phpParameterHints` or `features.phpReferenceHints`. Inferred types
  for untyped callback parameters use `features.phpClosureParameterHints`.
- **Refactoring** includes Extract Variable, Extract Method, Organize Imports,
  unused-import fixes and [PSR-4 class moves](docs/reference.md#moving-php-classes).
- **[PHPUnit navigation](docs/reference.md#phpunit-navigation)** links classes
  and their tests in both directions and offers to create missing tests.
- **Typed Twig variables** from controllers, components, globals and
  annotations, with member completion and navigation back to PHP. Opt-in
  strict rules report access on null and undefined variables.
- **Formatting**: PHP to
  [PER Coding Style 2.0](https://www.php-fig.org/per/coding-style/), Twig with
  Shopware's block conventions, and JSON, JavaScript, TypeScript and SCSS.
  Whole files, selections, or a whole project with `shopware-lsp format`.

### Project tools

- **Browsers** for routes, services, commands, Twig extensions, components,
  template usages and profiler requests.
- **Scaffolds** for controllers, commands, Twig extensions, compiler passes,
  tests, service files and DAL models, each previewed before it is written.
- **Administration modules from an entity**: describe a module in three
  lines of YAML and get a list page, a detail page, roles and snippets that
  stay in step with the entity. See [the guide](docs/admin-modules.md).

### Supported files

| File type | Examples of what is understood |
|---|---|
| PHP | Types, completion, navigation, references, rename, diagnostics, code actions, formatting |
| Twig | Templates, blocks, routes, translations, components, assets, typed variables, formatting |
| XML and YAML | Services, routes, DBAL type registrations, configuration, translations, validation |
| JavaScript and TypeScript | Administration components, snippets, routes, assets, formatting |
| Vue | Administration component templates, scripts, styles, props, slots, events and blocks |
| SCSS | Variables, mixins, functions, imports, feature flags, classes, colors, formatting |
| JSON | Snippets, theme configuration, Composer and Shopware metadata, entity snapshots, formatting |
| Dotenv, Dockerfile and Compose | Environment declarations, definitions, references and hover |

The [feature reference](docs/reference.md) has the complete catalog, and
[every inspection](docs/inspections.md) is listed with its codes.

## Command line and CI

The `shopware-lsp` binary runs the editor's analysis without an editor.

```bash
# Check a project the way the editor does, and fail the build on findings.
shopware-lsp --root /path/to/project check src tests

# Format, as a diff by default.
shopware-lsp --root /path/to/project format src

# Ask where something is defined or used.
shopware-lsp --root /path/to/project lsp definition src/Controller.php:24:18
shopware-lsp --root /path/to/project lsp type-definition src/Controller.php:24:18
shopware-lsp --root /path/to/project lsp declaration src/Controller.php:24:18
shopware-lsp --root /path/to/project lsp references src/Controller.php:24:18
```

Check reports and unified diff headers use forward slashes on every platform,
including Windows. In GitHub Actions, findings appear as annotations on the
pull request when you run the following step.

```yaml
- run: shopware-lsp check src
```

The exit code is 1 when an error is found. Use `--fail-on warning` to be
stricter, or `--fail-on off` to only report. `--format gitlab` writes a GitLab
Code Quality report. `check --update-baseline src` records
existing findings, so that only new ones fail. [Checking extensions in CI](docs/ci.md) has complete
examples for GitHub, GitLab and Bitbucket.

Commands that change files preview a diff and write only when asked. Run
`shopware-lsp help` for every command, and see the
[CLI reference](docs/reference.md#command-line-interface) for what `check`
needs from a project (installed dependencies and a compiled container).

## MCP and AI clients

Give your AI coding agent the same knowledge of the project that you have in
the editor: diagnostics, definitions, references, symbol search, code actions
and scaffolds, over the Model Context Protocol.

VS Code and Zed register the server for you. Any other MCP client can start
it:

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

Read and preview tools never modify files. Applying a code action requires its
exact title, and every edit is validated against the workspace root.

### How do I change this?

Ask for a Store API route, a service or a class, and the
`shopware_extension_points` tool lists every way to change it in the installed
Shopware version: extensions, events and decoration, each with the generated
subscriber, listener or decorator. In VS Code the same list is behind the
**Shopware: How do I change …?** code action.
[What it covers](docs/reference.md#extension-points)

### What runs here, and in what order?

Name an event, a service tag such as `shopware.cart.processor`, a route or a
service, and the `shopware_run_order` tool shows the whole chain: listeners,
tagged services and decorators in the order they run, with their priorities.
Your own classes are marked, and listeners of yours that never run are listed
with the reason, as is everything of plugins that are not active. In VS Code the same list is behind the
**Shopware: What runs for …, in what order?** code action.
Code lenses above your classes and listeners tell their place, such as
"Runs 4th of 10 in shopware.cart.processor".
[How the order is found](docs/reference.md#run-order)

### Which extensions change the same block?

A code lens above a Storefront, document or Administration block names the other extensions
that override it, and says when one of them does not call `parent()` and so can
drop what the others add. A click opens their overrides.

### Store review skills

The server ships [Store review skills](docs/store-review-rules.md#review-skills)
for questions that need evidence across files, releases or runtime states.
For a first submission, give a connected agent just the ZIP or checkout.
Try asking it to **use `shopware-store-review` for an initial review of
`custom/plugins/Example`. Rank confirmed findings, separate recommendations
and list what still needs a running shop.**

Clients supporting the [MCP Skills extension](https://skills.extensions.modelcontextprotocol.io/specification/beta/skills)
can discover the skills directly. In a client with MCP resources, open
`skill://shopware-store-review/SKILL.md` to read the same guide.

### Replacing route decorators

Core Store API routes publish extension events that a subscriber can use
instead of decorating the route. The `shopware-route-decorator-migration`
prompt has your agent read each route decorator of a plugin, look up the
event in the installed Shopware version and move the logic to a subscriber
where that keeps the behavior. Decorators that need to stay are listed with
the reason.

Start it from your client's prompt or slash command menu, optionally with the
`path` of one plugin. The same guide is available as a skill, so you can also
ask for it in your own words.

## Configuration

Projects work without a configuration file. To share settings with your team,
commit `.config/shopware-lsp.yaml`:

```yaml
# yaml-language-server: $schema=https://raw.githubusercontent.com/shopware/shopware-lsp/main/crates/projectconfig/schema.json
version: 1
shopware:
  targetVersion: "6.7"
indexing:
  exclude:
    - "**/generated/**"
diagnostics:
  overrides:
    - files: [src/Generated/**]
      enabled: false
```

The indexer follows directory symlinks by default, including a linked
`vendor`, `src` or plugin under `custom/plugins`. Use the path inside the
workspace in `indexing.exclude`. See [index discovery](docs/indexing.md#discovery)
for how duplicate paths and [live updates](docs/indexing.md#the-filesystem-watcher)
work.

Diagnostics can be tuned or switched off per file, directory, extension or
workspace. In VS Code, **Shopware: Configure Language Server...** opens a
searchable settings UI. See the
[configuration reference](docs/reference.md#project-configuration) and the
[JSON schema](crates/projectconfig/schema.json) for every option.

## Documentation

- [Installation](docs/installation.md)
- [Feature, command and configuration reference](docs/reference.md)
- [Inspection catalog](docs/inspections.md)
- [Symfony feature coverage](docs/symfony-plugin-roadmap.md)
- [Architecture and contributor documentation](docs/README.md)

## Contributing

Install [mise](https://mise.jdx.dev/), rustup and a C compiler. From the
repository root, run the following commands.

```bash
mise install          # Install the project tools
mise run build        # Build target/release/shopware-lsp
mise run check        # Check the server and both editor clients
```

Run `mise tasks` to list the available commands. See the
[local development guide](CONTRIBUTING.md#local-tooling) for the build
cache and toolchains, [AGENTS.md](AGENTS.md) for contributor rules and
[the architecture guide](docs/architecture.md) for how the server works.

## License

[MIT](LICENSE)
