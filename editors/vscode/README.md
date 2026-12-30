# Shopware Language Server for VS Code

Your editor finally understands Shopware and Symfony. Complete services, routes, snippets, entity fields and Administration components, jump to where they are defined, and find mistakes while you type.

It works in PHP, Twig, XML, YAML, JSON, JavaScript, TypeScript, Vue and SCSS. The server is included.

> **Experimental:** features may change, and you may find bugs or incomplete results.

## Get started

1. Install the extension.
2. Open the folder of a Shopware or Symfony project.
3. Wait for the first index to finish, then try **Go to Definition** on a route name, a snippet key or a service ID.

You need no configuration and no separate Twig extension.

## Features

### Shopware

- **How do I change this?** Lists the extensions, events and decorators for a route, service or class, and writes the code for you.
- **What runs here?** Shows the listeners, tagged services and decorators in the order they run.
- **Snippets:** complete keys, see all translations on hover, and create missing ones from a quick fix or a selected text.
- **Twig blocks:** find out when a block you override changed or was removed in Shopware, compare the versions and create new overrides.
- **Entities:** complete field paths in criteria, and create entities with their migrations in a visual designer.
- **Themes, icons, system configuration and feature flags:** complete, preview and navigate.

### Administration

- **Components:** complete tags, props, events, slots and models, with their types, defaults and allowed values.
- **Component code:** complete `this.`, refs, stores, services, entity fields and permissions.
- **Checks:** missing or wrong props, unknown blocks and components, and outdated components with a fix.

### Symfony and PHP

- **Services and routes** in PHP, XML, YAML and Twig, with checks for missing and misspelled names.
- **Typed Twig variables**, with completion for members of your PHP classes.
- **PHP:** types, references, rename, refactoring, moving classes and PHPUnit navigation.
- **Formatting** for PHP, Twig, JavaScript, TypeScript, CSS, SCSS and JSON.

The [documentation](https://github.com/shopware/shopware-lsp/blob/main/docs/README.md) describes every feature.

## Commands

Open the command palette and type `Shopware` or `Symfony`.

| Command | Does |
|---|---|
| **Shopware: New File…** | Creates controllers, commands, entities, components and more, with a preview |
| **Shopware: How Do I Change This?…** | Shows ways to change a route, service or class |
| **Shopware: What Runs Here, in What Order?…** | Shows what runs for an event, tag, route or service |
| **Shopware: Extend Twig Block** | Creates a block override in your extension |
| **Shopware: Show Twig Block Difference** | Shows what changed in a block since your override |
| **Shopware: Insert Snippet**, **Create Snippet from Selection** | Work with translations |
| **Symfony: Browse Routes…**, **Locate Service…**, **Run Console Command…** | Search your project |
| **Symfony: Browse Twig Components…**, **Browse Twig Extensions…** | See what templates can use |
| **Symfony: Browse Profiler Requests…** | Open recent requests from the local profiler |
| **Shopware: Configure Language Server…** | Changes settings in a searchable page |
| **Shopware: Force Reindex**, **Clear Index Cache…**, **Restart Shopware Language Server** | Help when results are outdated |

## AI agents

The extension registers a Shopware MCP server, so AI agents in VS Code can use diagnostics, navigation, code actions and generators. You need no `mcp.json`. The server starts when an agent first uses it.

Generators show a preview unless the agent asks to write. Set `shopwareLSP.mcp.enabled` to `false` to hide the server, or turn off single tools with `shopwareLSP.mcp.tools`. See [AI agents](https://github.com/shopware/shopware-lsp/blob/main/docs/ai-agents.md).

## Settings

Share settings with your team in `.config/shopware-lsp.yaml`. **Shopware: Open Configuration…** creates it. Your own VS Code settings win over the file.

| Setting | Default | Effect |
|---|---|---|
| `shopwareLSP.activationMode` | `auto` | `auto` starts only in Shopware and Symfony projects, `always` everywhere, `never` not at all |
| `shopwareLSP.serverPath` | | Uses another server executable, also for MCP |
| `shopwareLSP.phpExecutable` | `php` | The PHP that runs Symfony commands |
| `shopwareLSP.shopwareTargetVersion` | detected | Checks against another Shopware version |
| `shopwareLSP.phpExtensions`, `shopwareLSP.disabledPhpExtensions` | detected | PHP extensions to add or treat as missing |
| `shopwareLSP.features`, `shopwareLSP.domains` | all on | Turns editor features or areas such as `symfony.doctrine` off |
| `shopwareLSP.diagnostics.*` | on | Severities, inspections and rules for certain paths |
| `shopwareLSP.indexing.*` | on, 8 MiB | Excluded paths and the largest file to index |
| `shopwareLSP.mcp.enabled`, `shopwareLSP.mcp.tools` | on | The MCP server and its tools |

See [Configuration](https://github.com/shopware/shopware-lsp/blob/main/docs/configuration.md) for all keys and examples.

### Ignoring findings

The quick fix menu of a Shopware diagnostic can turn off that rule, or all diagnostics, for the file, directory, extension or workspace. You choose between the shared file and your own settings. It applies immediately.

### YAML completion

The extension contains schemas for `.config/shopware-lsp.yaml` and `admin-modules.yaml`. With the [YAML extension](https://marketplace.visualstudio.com/items?itemName=redhat.vscode-yaml), their keys complete and are checked. It is optional.

## Good to know

**The server does not start.** The extension looks for a Shopware or Symfony `composer.json` or `composer.lock`, an app `manifest.xml`, `config/bundles.php` or `.config/shopware-lsp.yaml` in the root of the folder. If your project has another layout, set `shopwareLSP.activationMode` to `always`. The output channel **Shopware Language Server** shows what happens.

**Several workspace folders.** Each project folder gets its own server, index and settings. When one folder contains another, the outer one covers both. Commands use the project of the open file, and ask when that is unclear.

**Previews.** Select **Switch to Pre-Release Version** on the extension page to try new features early.

**Feedback.** Report problems on [GitHub](https://github.com/shopware/shopware-lsp/issues), with the versions of the extension and your Shopware project.
