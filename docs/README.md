# Documentation

New here? [Install](installation.md) the server, open a Shopware or Symfony project, and look
up the [features](#features) for the files you work on.

## Using the server

| Page | Read it to |
|---|---|
| [Installation](installation.md) | Set up VS Code, PhpStorm, Zed, another editor or the command line |
| [Configuration](configuration.md) | Change severities, exclude files and share settings with your team |
| [Diagnostics](diagnostics.md) | Fix, ignore and tune findings |
| [Command line](cli.md) | Check, fix and format a project in the terminal |
| [Checking extensions in CI](ci.md) | Copy a pipeline for GitHub, GitLab or Bitbucket |
| [AI agents](ai-agents.md) | Connect a coding agent and see its tools |

## Features

| Page | Covers |
|---|---|
| [Extending Shopware](features/extension-points.md) | Ways to change a route or service, run order, competing block overrides |
| [Twig](features/twig.md) | Templates, block versioning, typed variables, components, icons |
| [App scripts](features/app-scripts.md) | Hooks, criteria, writes and permissions of Shopware apps |
| [Administration](features/administration.md) | Vue components, modules, permissions, stores, API services |
| [Administration modules](admin-modules.md) | Generating list and detail pages for an entity |
| [Data Abstraction Layer](features/dal.md) | Criteria, required fields, entity designer, DBAL |
| [Symfony](features/symfony.md) | Services, routes, configuration, Messenger, translations, assets |
| [PHP](features/php.md) | Completion, refactoring, moving classes, PHPUnit |
| [SCSS and themes](features/scss-and-themes.md) | Variables, mixins, imports, `theme.json` |
| [Snippets and configuration](features/snippets-and-config.md) | Snippets, system configuration, feature flags |
| [Formatting](features/formatting.md) | The styles for each language |

## Rules

| Page | Covers |
|---|---|
| [Inspection list](inspections.md) | Every inspection and code, with how to fix it (generated) |
| [Store review rules](store-review-rules.md) | Checks and agent skills for Store submissions |
| [Twig markup rules](twig-markup-rules.md) | Checks for Storefront templates |

How the rules compare with other tools: [Shopware Rector](shopware-rector-parity.md),
[phpstan-shopware](phpstan-shopware-parity.md), [TwigStan](twigstan-parity.md) and the
[PhpStorm Symfony plugin](symfony-plugin-roadmap.md).

## For editor integrators

| Page | Covers |
|---|---|
| [Custom commands](custom-commands.md) | The `shopware/…` protocol methods |
| [PhpStorm integration](phpstorm-integration.md) | The contract between the server and the PhpStorm plugin |

## For contributors

Start with [CONTRIBUTING.md](../CONTRIBUTING.md). Then read
[Architecture](internals/architecture.md), [Parsers](internals/parser-architecture.md) and the
page of the part you change.

| Page | Covers |
|---|---|
| [Architecture](internals/architecture.md) | Processes, layers, lifecycle, concurrency and an example from end to end |
| [Parsers](internals/parser-architecture.md) | Lexing, error recovery, the syntax tree, query helpers, adding a language |
| [Indexing](internals/indexing.md) | File discovery, transactions, cache versions, the watcher, writing an indexer |
| [Server and providers](internals/lsp-server.md) | Dispatch, documents, writing a provider, CLI and MCP |
| [Writing diagnostics](internals/writing-diagnostics.md) | Recipes for new rules and quick fixes |
| [Diagnostics pipeline](internals/diagnostics-pipeline.md) | How findings are produced, cached, configured and fixed |
| [Refactoring engine](internals/refactoring-engine.md) | Edits, plans, validation, rename, scaffolds |
| [PHP engine](internals/php-semantic-engine.md) | Binder, resolver, inference, types and stubs |
| [PHP formatter](internals/php-formatter.md) | Token stream, safety checks, testing a change |
| [Benchmarks and stubs](internals/development.md) | Real-world tests, measuring performance, updating PHP stubs |
| [Contributor rules](../AGENTS.md) | Invariants, conventions and checklists |
| [Crate conventions](../crates/CONVENTIONS.md) | How crates are organized |
| [Releasing](../RELEASING.md) | Channels, artifacts and the release process |

### Where to start

| You want to | Read |
|---|---|
| Support new syntax | [Parsers](internals/parser-architecture.md), then `crates/parser-<lang>/src` |
| Add completion, hover or navigation | [Writing a provider](internals/lsp-server.md#writing-a-provider) and [querying nodes](internals/parser-architecture.md#querying-nodes) |
| Add a diagnostic or quick fix | [Writing diagnostics](internals/writing-diagnostics.md) |
| Index something new | [Writing an indexer](internals/indexing.md#writing-an-indexer) and the [worked example](internals/architecture.md#a-worked-example-end-to-end) |
| Change PHP types or inference | [PHP engine](internals/php-semantic-engine.md) |
| Find out why a quick fix is disabled | [Plan validation](internals/refactoring-engine.md#validation) and [element anchors](internals/diagnostics-pipeline.md#the-diagnostic-envelope-and-element-anchors) |
| Make something faster | [Performance guardrails](internals/architecture.md#performance-guardrails) |

### Plans and records

These describe a decision or the state at one point in time, so they can name code that has
changed since.

- [PHP roadmap](internals/php-roadmap.md)
- [Move to Tokio](internals/tokio-migration.md)
- [Diagnostics architecture steps](internals/diagnostics-roadmap.md)
- [Maintainability review](internals/maintainability.md)
- [Performance reviews](internals/performance-review.md)
