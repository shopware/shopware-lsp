# Shopware Language Server Reference

This document preserves the exhaustive feature, command, configuration,
architecture, and performance reference for Shopware Language Server. For the
user-focused introduction and installation guide, start with the
[project README](../README.md).

Editor authors can use the versioned integration contract and framework-only
presentation profile documented in the
[PhpStorm LSP integration guide](phpstorm-integration.md). The profile
keeps Shopware and Symfony intelligence in the server while leaving generic
PHP presentation to the host IDE.

## Command-line interface

Running `shopware-lsp` without a command keeps the editor-compatible behavior
and starts the language server on stdin/stdout. The same production workspace,
indexes, providers, diagnostics, and refactoring engine are also available from
the terminal:

```bash
shopware-lsp help
shopware-lsp version
shopware-lsp --root /path/to/project --json info
shopware-lsp --root /path/to/project index
shopware-lsp --root /path/to/project index --force
shopware-lsp --root /path/to/project info --stats
shopware-lsp cache
shopware-lsp --root /path/to/project cache clear
shopware-lsp cache clear --stale
shopware-lsp --root /path/to/project check src tests
shopware-lsp --root /path/to/project check --fail-on error src/Controller.php
shopware-lsp --root /path/to/project format src/Resources/views
shopware-lsp --root /path/to/project format --write src/Resources/views
shopware-lsp --root /path/to/project lsp definition src/Controller.php:24:18
shopware-lsp --root /path/to/project lsp references src/Controller.php:24:18
shopware-lsp --root /path/to/project lsp workspace-symbol customer.detail
shopware-lsp --root /path/to/project lsp workspace-symbol --fresh customer.detail
shopware-lsp --root /path/to/project lsp codeaction --kind quickfix src/Controller.php:24:18
shopware-lsp --root /path/to/project lsp codeaction --kind refactor.extract --end-line 30 --end-column 1 src/Controller.php:24:1
shopware-lsp --root /path/to/project lsp rename -d src/Controller.php:24:18 NewName
shopware-lsp --root /path/to/project lsp move-class src/Order.php src/Domain/Order.php
shopware-lsp --root /path/to/project mcp
```

Workspace commands run only for detected Shopware or Symfony roots. Detection
is intentionally bounded to root metadata: Shopware Composer metadata or app
manifest files, `symfony/framework-bundle` or `config/bundles.php`, and the
committed `.config/shopware-lsp.yaml` opt-in. Use `info` to see
the detected kind, its evidence and the configuration in effect; `info --stats`
adds index, cache and memory statistics, and `info --json` prints the complete
effective configuration. For an
unusual but intentional root, either add the project configuration or pass the
global `--allow-unsupported-project` flag. The language server applies
the same guard.

The MCP server always starts, because clients launch it for every project
they open and show an exit as a failed server. In a root without those
markers, or with a project or editor configuration that cannot be read, it
is inactive: it completes the handshake, offers no tools, gives the reason in
its instructions and on stderr (`Shopware MCP inactive: …`), and never indexes
the root. Only a root that does not exist, or a failing project detection,
still ends it.

The commands people and CI run are at the top level: `check`, `index`, `info`,
`cache`, `serve` and `mcp`. Everything that asks the language server what an editor
would ask (hover, definition, rename, code actions, raw requests) is below
`lsp`; `shopware-lsp lsp --help` lists the requests by what they take.
`info --project-only` only detects the project, without opening the workspace:
editors use it to decide whether to start the server.

`cache` lists the index caches of every project on this machine with their
size, when they were last written and their state; it opens no workspace, so
it also works when a cache does not. `cache clear` deletes the cache of the
current project, `cache clear --stale` those whose project is gone or that are
outdated or unidentified and were not written for a week, and
`cache clear --all` all of them; `--dry-run` shows what would go. A cache that
a running server or command has open is kept: stop it first, or rebuild the
index in place with `index --force`. Editors offer the same through
`shopware/cache/list` and `shopware/cache/clear` (VS Code: "Shopware: Clear
Index Cache…").

Positions are one-based `file:line:column` values. Structured feature commands
emit JSON. `check` and `info` default to readable text; pass the global `--json` flag
for machine-readable output. Global flags work before or after the command,
and `shopware-lsp help <command>` (or `<command> --help`) lists every flag.
Flags are GNU-style (`--root DIR`, `--root=DIR`, `-w`); the single-dash
spelling of earlier releases (`-root`) is rejected with a hint. `check` recursively
expands directory targets and accepts multiple, overlapping files or
directories. It uses up to four diagnostic workers by default; pass
`--workers 1` for serial analysis or another positive limit for a particular
machine.

On a terminal `check` groups the findings below their file and shows a live
status line while the workspace indexes and the files are checked; elsewhere
(a pipe, a CI log) it prints one `path:line:column: severity: message [code]`
line per finding and no status. Choose the layout explicitly with
`--format pretty` or `--format concise`: the concise lines are what terminals
and editors link to a position. Either way:

- paths are relative to the current directory when the file is below it,
  otherwise to the workspace root (`--json` keeps full URIs);
- findings are written to standard output as each file finishes, in path
  order, and the summary (counts per severity, files, duration) goes to
  standard error;
- the exit code is 1 when a finding reaches `--fail-on` (`check.failOn` in the
  project configuration, by default `error`), and the summary is the only
  message. Pass `--fail-on off` to report without failing.

`check` prints a note to standard error, also with `--json`, when the packages
in `composer.json` are not installed, or when Administration files are checked
and the Shopware Administration is not part of the project. Findings about
undefined classes, components and snippets are unreliable then. An extension
that only requires `shopware/core` is best checked inside a Shopware project
that contains it (`custom/plugins/MyPlugin`).

Run `check` on a fully set-up project: dependencies installed (`composer
install`, the Administration and Storefront `npm ci`) and the Symfony container
compiled once, for example with `bin/console` (or `bin/ci` in the Shopware
repository). The compiled container under `var/cache` supplies the services
and parameters that bundles register at compile time; without it, missing
services and parameters are not reported and `check` prints a note saying
so (editors show it in the server's output). Any environment's debug container
(`var/cache/<env>/*DebugContainer.xml`) is read: the development one is
preferred, then the newest. Configuration parameters of a bundle that is not
part of that container, such as a plugin that is not installed, are not
reported. In the Shopware repository, the Storefront's SCSS libraries must
also be copied to its `vendor` directory (`node copy-to-vendor.js`) for
Bootstrap's variables to resolve.

In a GitHub Actions job (`GITHUB_ACTIONS=true`) `check` prints
`--format github` unless a format is named: one workflow command per finding,
which GitHub shows as an annotation on the file and line in the pull request.

```yaml
- run: shopware-lsp check src
```

Errors and warnings keep their level, info and hint findings become notices,
the rule ID is the annotation title, and paths are relative to
`GITHUB_WORKSPACE`. When the job checks its own repository out below that
directory, such as an extension in `custom/plugins` of a Shopware checkout,
paths are relative to that checkout, so that GitHub finds the files in the pull
request. The summary still goes to standard error and the exit code
is unchanged. GitHub shows a limited number of annotations per step (10 per
level) and per job (50); the job log lists every finding.

`--format gitlab` writes a GitLab Code Quality report to standard output and the
concise lines to standard error. Errors are `major`, warnings `minor`, the rest
`info`. Paths are relative to the job's repository, as for GitHub, and the
fingerprint of a finding does not depend on its line. It is never chosen
automatically, because GitLab reads the report from a file:

```bash
shopware-lsp check --format gitlab src > gl-code-quality-report.json
```

See [checking extensions in CI](ci.md) for complete GitHub, GitLab and Bitbucket
examples with caching.

A baseline lets a project with existing findings use `check` as a gate at once.
`check --update-baseline PATH` records how many findings each rule has in each
file, in `.config/shopware-lsp-baseline.yaml`:

```yaml
src/Service/Foo.php:
  php.undefined: 2
```

Commit the file. Later checks hide these findings in every format, and they do
not count for the exit code; the summary says how many there are, and
`--no-baseline` shows them. Editors keep showing them.

- When a file has more findings of a rule than recorded, all findings of that
  rule in the file are reported, because which one is new is unknown.
- When there are fewer, `check` says so and does not fail. Run
  `--update-baseline` again to lower the numbers.
- An update replaces the entries of the files it checks, with `--only` just
  those of the selected rules, and drops files that no longer exist. Use the same
  `--severity` as the check in CI.
- Extensions in `custom/plugins`, `custom/static-plugins` and `custom/apps` have
  their own baseline in their own `.config` directory, with paths relative to the
  extension, so it also works when CI puts the extension into a Shopware project.
  A baseline that already exists in a parent directory, such as the project's, is
  used instead.
- Without the project's dependencies most findings are wrong, so
  `--update-baseline` refuses to run then. Create the baseline in the same setup
  as in CI: an extension that is checked inside a Shopware project has other
  findings on its own.

A finding that `check` can fix on its own ends in `[fixable]` (`"fixable": true`
in `--json`), and the summary counts them. `check --fix` applies those fixes to
the files and reports what is left; the exit code then reflects the remaining
findings only. A finding is fixable when the server offers exactly one
preferred quick fix for it and that fix edits nothing but the checked file.
Fixes that need a choice between alternatives, an editor command, or a change
to another file (creating a template, adding a service argument to
`services.xml`) are not applied: use `lsp codeaction` for them. The fixes of one
file are applied one after another, checking the file again after each, so
fixes that affect each other (two renamed references sharing an import) come
out right. Review the result with `git diff`.

`format PATH…` runs the document formatters of the language server over files
and directories; PHP, Twig, JSON, JavaScript, TypeScript and SCSS files have one,
and other files below a directory are skipped. A file with syntax errors is
left as it is. It prints a unified diff of what would change and exits
with 1 when a file is not formatted, so it can gate CI. `--write` (`-w`)
formats the files, `--check` lists the unformatted files without the diff, and
`--json` reports `{ "written", "files", "changed" }`. `--indent-width COUNT`
(default 4) and `--use-tabs` set the indentation, as an editor's `tabSize` and
`insertSpaces` do. A formatted file ends with one line break. Excluded paths of
the project configuration are skipped as in `check`.

`check --only RULE` narrows a run to particular rules, so one kind of problem
can be reviewed or fixed at a time:

```bash
shopware-lsp check --only php.unusedImport --fix src
shopware-lsp check --only 'twig.html.*' --only php.deprecated src
```

A value is a rule ID or a prefix ending in `.*`; the flag repeats and takes
comma-separated values. Only the selected rules are reported, count for the
exit code and are fixed by `--fix`; every other finding of the file stays
untouched. A value that matches no rule is an error. A selected rule is
reported whatever its severity unless `--severity` is given, and a rule that
is off unless configured is turned on for the run. The project configuration
still decides about a rule it mentions: one it sets to `off` stays off, and
the run says so. All rules are still analyzed, so a narrowed run is not
faster.

Colors follow the global `--color auto|always|never` flag: `auto` colors
terminals only, `NO_COLOR` turns colors off and `FORCE_COLOR` or
`CLICOLOR_FORCE` turn them on. The status line also appears for `index` and
for the other workspace commands while they wait for the index; `-v` replaces
it with plain progress lines.

`lsp codeaction --exec`, `lsp rename` and `lsp move-class` preview a unified diff unless `-w` is
supplied, so commands do not modify source files by default.

`lsp workspace-symbol` normally reads the populated SQLite FTS catalog directly,
without restoring the PHP semantic graph or rescanning the workspace. Use
`--fresh` when a one-shot command must validate the filesystem through the
full production LSP session first. Textual relevance is ranked before explicit
symbol tiers; equally relevant PHP types rank above PHP globals, framework
objects, PHP members, and framework members.

The CLI exposes completion, definition, type definition, declaration,
implementation, references, hover, signature help, call/type hierarchy,
document and workspace symbols,
highlights, folding ranges, links, semantic tokens, inlay hints, code lenses,
selection ranges, linked editing, colors, code actions, and rename. Use
`shopware-lsp lsp execute` to list the registered `shopware/...` analytics and
generator requests, or `shopware-lsp lsp request` as a generic JSON-RPC escape
hatch.

In the full PHP profile, `lsp definition` on a variable goes to its binding.
Use `lsp type-definition src/Controller.php:24:18` to jump to the inferred
object types of a variable, property, or call. Unions and intersections can
return multiple locations. Scalars and `null` have no source location.
Use `lsp declaration src/Controller.php:24:18` to find the interfaces and
abstract methods a method implements. Other symbols and methods without a
contract go to their own declaration. The corresponding feature switches
are `features.typeDefinition` and `features.declaration`.

Use `lsp call-hierarchy src/Controller.php:24:18` on a PHP function or method
name to see its callers and the functions and methods it calls. Each result
groups the call sites for a single caller or callee. For `new Child()`, the
hierarchy shows the constructor that runs, even if the parent declares it.
Calls inside closures and arrow functions are excluded from the enclosing
method. The hierarchy also skips unresolved dynamic calls and expressions
such as `$object->method(...)` that create a callable without invoking it.
The full PHP profile uses the existing `features.callHierarchy` switch.

Use `lsp inlay-hints src/Controller.php` to inspect call-site hints. In the full
PHP profile, positional arguments can display their parameter name and a
leading `&` for pass-by-reference parameters. For example, given
`function fill(&$target, $count)`, the call `fill($items, 3)` shows
`&target:` and `count:`. A matching variable name hides the name label but
keeps the `&`. Variadic parameters show the name once. Named arguments,
unpacked arguments and calls without a unique target get no labels.

The server also shows inferred parameter types inside closures and arrow
functions passed as callbacks. For example, `array_map(fn($n) => $n + 1, [1, 2])`
shows `int` before `$n`. Types can come from the iterated array or a PHPDoc
callable signature, including resolved templates. Parameters with native type
declarations, unknown types or `mixed` receive no type hint.

All three hints default to enabled. To hide parameter names, set
`features.phpParameterHints: false` in the workspace configuration. Set
`features.phpReferenceHints: false` to hide reference markers and
`features.phpClosureParameterHints: false` to hide inferred callback types.
The shared
`features.inlayHints` switch controls all inlay hints.

Use `lsp semantic-tokens src/Controller.php` (or a `.html.twig` template) to
inspect highlighting. In the full profile, `features.semanticTokens` covers PHP
namespaces, imports, types, enum cases, functions, methods, properties,
constants, parameters and local variables, as well as Twig blocks, macros,
imports, variables, parameters, filters, functions, tests, PHP-backed member
chains, `{% types %}` declarations and Twig components outside Administration
Vue markup. Traits use the `type` token. Class and global constants use
`readonly` property and variable tokens respectively. The CLI reports modifier
bits in legend order (`declaration`, `readonly`, `static`, `abstract`,
`deprecated`, `modification`, `defaultLibrary`). Supported Symfony string
arguments retain their JSON, CSS selector and XPath highlighting, and Twig
comments retain `@var`, `@prop` and `@block` annotation highlighting.

Operational flags include `--profile-cpu`, `--profile-mem`, and
`--profile-trace`. `serve` additionally supports `--logfile`, `--rpc-trace`, a
runtime profiling endpoint through `--debug`, and a single-client TCP or Unix
socket through `--listen`.

### MCP server

The `mcp` command exposes the production workspace index, diagnostics, and
refactoring engine to AI clients over MCP's stdin/stdout transport. For
example, an MCP client configuration can launch one server per workspace:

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

The server advertises diagnostics, code actions, hover, definitions,
type definitions (`shopware_type_definition`), declarations
(`shopware_declaration`), references, and workspace-symbol search.
`shopware_explain_diagnostic` takes a diagnostic code or an inspection ID and returns what the rule reports, how to
fix a finding, what the rule deliberately leaves alone, how to opt out in the
code, and how to configure or suppress it: the explanations of the
[inspection reference](inspections.md), so an agent does not have to guess
from a one-line message.

`shopware_admin_components` searches the registered Administration components
by name, and `shopware_admin_component` returns the contract of one: props,
events, `v-model` bindings, slots and Twig blocks after parents, mixins and
overrides are applied, with the file of everything another file declares. Pass
`sections` to select parts; `methods`, `computed`, `data` and `inject` are only
returned on request. Clients that attach resources can read the same data as
Markdown: `shopware-admin://components` lists all names, and the template
`shopware-admin://component/{name}` describes one component. Disabling a tool
also disables its resource, and both need the `administration` domain. Listing
resources does not index the workspace; reading one does.

`shopware_dal_entities` looks up DAL entities. With `entity` it returns the
fields and associations the entity has at runtime, including those entity
extensions add: columns, primary keys, what a create requires, allowed values
and the entity behind each association. `associationPath` follows
associations first, so `order` with `lineItems.product` describes `product`; a
wrong segment is reported with similar associations. With `search`, or without
arguments, it lists entity names. It only reads and needs the `shopware.dal`
domain; the `shopware_entity_schema_*` tools below create and edit
definitions.

`shopware_extension_points` answers "how do I change this?" for a route name,
route path, service ID, class or `Class::method`: the extensions and events its
code publishes and the type a decorator implements, best way first. Every way
carries the arguments for `shopware_scaffold` that write it. See
[Extension Points](#extension-points). It needs the `symfony.services` domain.

`shopware_run_order` answers "what runs here, and in what order?" for an event,
a service tag, or anything `shopware_extension_points` takes: the listeners of
an event, the services with a tag and the decorators around a service, first one
first, with priorities, origin and where each is registered. See
[Run Order](#run-order). It needs the `symfony.services` domain.

The server also exposes the production
Shopware/Symfony scaffold generators through `shopware_scaffold_catalog` and
`shopware_scaffold`. A scaffold call previews a unified diff by default; pass
`write: true` to create its validated files. For an artifact of a plugin the
plugin directory is enough: a migration goes to `src/Migration`, an
Administration component below `src/Resources/app/administration/src`. Any
other directory is used as it is. `shopware_admin_api_service`
takes the path of a PHP controller and generates its typed Administration API
service, or adds the actions an existing service lacks (`method` selects
one); it previews and writes the same way. `shopware_admin_module` takes a
plugin directory and the names of its entities, adds them to
`admin-modules.yaml` and [generates their Administration
modules](admin-modules.md) in one call. Without entities it regenerates what
the file describes. `format` in the answer to a call with entities explains
that file, and `notes` name the associations a page leaves out. To show an entity to customers, `shopware_scaffold` has two kinds that take
the plugin directory and the entity as name. `store-api-route` writes a list
and a detail route with their abstract classes and responses, and imports them
in `routes.yaml` when no route configuration covers them. `storefront-page`
adds a controller, page loaders, events, templates and snippets for a list and
a detail page, writes the routes too when the entity has none, and requires
`shopware/storefront` in the `composer.json`. The routes return a record only
while its flags (`active`, `approved`, `enabled`, `published`, `status`,
`visible`) are true and today lies in its period (`publishedAt`, `validFrom`,
`validUntil`, `activeFrom`, `expiresAt` and the like, empty means open). Records
of its to-many associations are filtered by the same rules. The pages print the
fields with the `ApiAware` flag. `notes` in the answer say what is left to do or
to decide: other flags, dates and enums that may matter, fields without the
flag, and associations the pages do not show. An entity that leads to a customer,
directly, through an order or through another entity of the plugin, gets routes
and pages that need a login and only return the records of that customer.
The typed DAL entity workflow is
available through `shopware_entity_schema_write`, `_field_types` and
`_reconcile`.

`shopware_entity_schema_write` creates, changes and extends entities in one
call, one or several that refer to each other. A new entity names its class
and its fields, and a relation names its target entity:

```json
{
  "directory": "custom/plugins/AcmeBlog",
  "entities": [
    {
      "className": "BlogPost",
      "entityName": "acme_blog_post",
      "fields": [
        { "kind": "string", "propertyName": "title", "translated": true, "required": true },
        { "kind": "many-to-one", "propertyName": "cover", "targetEntityName": "media" },
        { "kind": "many-to-many", "propertyName": "products", "targetEntityName": "product" },
        { "kind": "one-to-many", "propertyName": "comments", "targetEntityName": "acme_blog_comment" }
      ]
    },
    {
      "className": "BlogComment",
      "entityName": "acme_blog_comment",
      "fields": [
        { "kind": "many-to-one", "propertyName": "post", "targetEntityName": "acme_blog_post", "required": true },
        { "kind": "long-text", "propertyName": "content" }
      ]
    }
  ]
}
```

The order does not matter: a table is created before the foreign keys to it,
and a field whose target is created later is added afterwards. Mapping
definitions of many-to-many fields are created too, one for both directions.
When one entity is refused, every file is restored and the error names the
entity, the field and the reason.

Entities outside of the plugin get their side of an association too: a product
gets `acmeBlogPosts`, a language the translations. These fields go into one
`BulkEntityExtension` in `src/Extension`, or into the one the plugin already
has. A plugin that supports Shopware before 6.6.10, which lacks that class,
gets an `EntityExtension` for each entity. An entity of the plugin is not
changed for this; `notes` names each one that lacks its side.

An entity the plugin already has is changed by what differs. It is found by
its `entityName`, and a field by its `propertyName`:

```json
{
  "directory": "custom/plugins/AcmeBlog",
  "entities": [
    {
      "entityName": "acme_blog_post",
      "fields": [
        { "kind": "int", "propertyName": "readingTime" },
        { "propertyName": "teaser", "required": true, "migrationDefault": "''" },
        { "propertyName": "cover", "renameTo": "image" }
      ],
      "removeFields": ["subtitle"]
    },
    {
      "entityName": "product",
      "fields": [
        { "kind": "many-to-one", "propertyName": "acmeMainPost", "targetEntityName": "acme_blog_post" }
      ]
    }
  ]
}
```

A new field needs its `kind`, a known one only what changes. `renameTo`
renames the property and, when the column follows its name, the column with its
data. Associations in other classes of the plugin that point to a renamed or
removed column are changed with it. `removeFields` and `removeIndexes` remove,
and a given index replaces the one of the same name. An entity outside of the
plugin, such as `product`, gets the fields through the extension class
described above. The diff of every changed class and the migration are in the
answer.

A change that loses data (a dropped column or table, a narrower type, another
primary key) is refused with what would be lost until the call says
`allowDestructive: true`. When a definition was changed by hand after the last
schema snapshot, the call is refused until `driftDecision` says whether the
migration takes that along (`migrate`) or the database already has it
(`adopt`); an entity without any change in the call is enough for that.

The server derives the rest: the directory (`src/Content/<className>`), the
`id` field, columns, target classes, the version field of a relation to a
versioned entity, and the migration. It never changes a value the spec sets or
a field the call does not name.

Call `_field_types` without an ID to filter or list available kinds. Each ID,
such as `specialized:EmailField`, is a `kind` of `shopware_entity_schema_write`.
An exact ID returns one copyable template with every option of the field. Changed definitions retain
typed behavior and metadata flags, scoped `ApiAware` sources, `JsonField`
property mappings and defaults, and version-gated to-one association shapes
rather than flattening them into raw PHP.

The tools `_bootstrap`, `_search`, `_load`, `_preview` and `_apply` of 0.4.0
are gone. A project configuration may still name them; `false` for
`shopware_entity_schema_apply` turns `shopware_entity_schema_write` off.

Indexing is lazy on the first analysis or scaffold call and the resulting
workspace session is reused. Files a tool writes are indexed before it
answers, so the next call sees them. Tool paths may be absolute or workspace-relative;
positions and returned ranges are one-based. Every returned workspace edit is
validated against the workspace root. Read and preview tools never modify the
workspace. The MCP tools scope diagnostic fixes to the requested cursor or
selection. Applying a code action requires an exact title returned by
`shopware_code_actions`, writes the affected files, and returns a unified diff.

The bundled VS Code extension runs one language-server and registers one MCP
definition for each effective supported workspace folder; manual JSON
configuration is only needed for other MCP clients. In overlapping multi-root
workspaces, the outermost supported folder owns its descendants so the same
files are never indexed twice. A supported descendant becomes active when its
parent is disabled or unsupported. Set
`shopwareLSP.mcp.enabled` to `false` to opt a workspace folder out. Individual
tools can be disabled locally with `shopwareLSP.mcp.tools`, or for every client
through the committed `mcp.tools` project configuration. Tool keys are the
exact public names shown by MCP `tools/list`; unknown names are rejected.

## Features

### Symfony Service Support
- Service ID completion in PHP, XML, and YAML files
- Navigation to service definitions from PHP, XML, and YAML
- PHP class code lenses for service definitions and public-constructor code
  lenses for effectively autowired services, including defaults, parent
  inheritance, and PSR-4 prototypes
- Parameter reference completion and navigation in XML files
- Service tag completion in XML files
- Service class completion in XML and YAML files
- Tag-based service lookup and navigation
- YAML service configuration support with `@service` reference completion
- Exact-edit YAML service-option completion in block/flow definitions and
  `_instanceof` rules, excluding already configured keys and marking legacy
  factory/scope/autowiring settings deprecated
- YAML scalar keyword and standard-tag completion, config-aware
  `!php/const`, Symfony 6.2+ `!php/enum`, and Composer-version-aware service
  argument tags such as `!tagged_iterator`, `!tagged_locator`, and
  `!service_locator`
- Native PHP configurator indexing for `set`, `alias`, `remove`, `load` /
  `exclude` prototypes, parameters, defaults, and inheritance-aware
  `instanceof` tags
- PHP array service `arguments` and nested `calls` provide percent-wrapped
  parameter completion, definition navigation, and missing-reference
  diagnostics; array `decorates`, `parent`, service, and tag values share the
  normal container intelligence, while configured call/factory methods resolve
  through explicit classes or service IDs
- PHP configurator completion/navigation for `service()`, `param()`,
  `tagged_iterator()`, `tagged_locator()`, and `::class` references
- PHPDoc `#Service` and `#Parameter` assistant contracts on function,
  constructor, or method parameters provide exact container-name completion and
  definition navigation plus missing-reference diagnostics and typo fixes at
  matching call arguments, including inherited interface declarations
- Service completion, navigation, and missing-reference diagnostics for
  `AutowireLocator`, `AutowireServiceClosure`, `AutowireMethodOf`, and
  `AutowireCallable`; callable methods resolve service aliases or `::class`
  receivers and expose only public instance methods
- Tag completion and navigation for PHP `tagged_iterator()` /
  `tagged_locator()` helpers and `TaggedIterator`, `TaggedLocator`,
  `Autoconfigure`, and `AutoconfigureTag` attributes
- Deployment-environment completion for the Symfony `When` attribute
- Persistent PSR-4 prototype expansion from PHP, XML, and YAML resource/exclude
  declarations, with prototype-to-class navigation
- Deprecated service metadata from XML/YAML/PHP definitions and compiled
  containers, with deprecated completion items and hint diagnostics for
  services or their PHP classes
- XML/YAML service-tag contract diagnostics for conventional tags such as
  `twig.extension`, `security.voter`, and
  `kernel.event_subscriber`, including modern/legacy interface alternatives
- Symfony XML/YAML container-constant and enum completion, PHP
  go-to-definition, and missing-reference diagnostics for global, inherited
  class, and enum constants/cases, including modern and legacy `!php/const`,
  `!php/enum`, and backed-enum `->value` YAML syntax
- Typed PHP `ParameterBagInterface` and `ContainerBagInterface` `get()` /
  `has()` calls use container-parameter completion, navigation, and missing
  diagnostics without being misclassified as service-container access
- Typed `ContainerInterface::getParameter()` / `hasParameter()` reads and
  `ParameterBagInterface` / `ParametersConfigurator::set()` calls provide
  parameter completion and navigation; missing diagnostics remain read-only
- YAML named constructor-argument completion and PHP declaration navigation,
  with inherited-constructor support, exact invalid-key diagnostics, and typo
  replacement actions; name-only and typed `_defaults.bind` keys navigate to
  matching constructor parameters across explicit and prototype services
- XML/YAML positional constructor and configured-method argument inlay hints,
  showing the mapped PHP parameter name or object type across inherited methods
- Clickable resolved route-controller inlay hints for YAML/XML controller
  literals and PHP route declarations, including service aliases and invokable
  controllers
- YAML `calls`, tag callbacks, modern tuple/string factories, and legacy
  factory fields plus XML `<call>`, `<factory>`, and legacy factory attributes
  complete inherited public PHP methods with exact edits and navigate to their
  declarations
- Constructor and configured-method service-reference type validation across
  XML, YAML, and PHP configurator/legacy-array definitions, with interface,
  inheritance, nullable/union support, unsaved local definitions, and
  syntax-preserving compatible-service replacement actions
- Missing configured XML/YAML call, callback, and factory-method diagnostics
  resolve the actual receiver and offer typo replacement or cross-file
  create-method actions
- Interactive Symfony service-definition generation from PHP classes in YAML,
  XML, PHP fluent-configurator, and PHP-array formats, with inferred
  constructor/setter service arguments and conventional tags
- Multi-class service-definition analytics reuse the same four renderers and
  report up to 15 compatible service IDs for every ambiguous constructor or
  setter parameter, both as structured data and format-correct comments;
  `Symfony: Generate Service Definitions…` opens the combined result
- Interactive compiler-pass creation for Symfony bundle classes, including an
  import-aware `build()` registration edit and a new
  `DependencyInjection/Compiler/*Pass.php` implementation
- Forward and reverse service code lenses for `decorates` and `parent`
  relationships across PHP, XML, and YAML definitions
- Structured service location by ID or PHP class correlates aliases, resolved
  classes, decorators, parents, tags, deprecations, explicit definitions,
  compiled metadata, and PSR-4 prototype origins. It returns bounded source
  previews with exact locations; `Symfony: Locate Service…` exposes the
  multi-definition navigator

### Routing
- Exact-edit YAML route-option completion in block and flow declarations,
  excluding already configured keys and marking legacy `pattern` deprecated;
  `requirements` keys are completed from sibling path placeholders, while
  `path` values offer indexed route patterns with route-name details
- Indexed route-pattern completion in positional or named PHP `#[Route]`
  paths and legacy `@Route` docblock paths, preserving the surrounding quotes
- Conventional route-name suggestions in native and legacy PHP route metadata,
  derived from controller namespaces, class names, and action methods
- PHPDoc `#Route` assistant contracts on function, constructor, or method
  parameters provide exact route-name completion, definition navigation,
  missing-reference diagnostics, and typo fixes at matching call arguments,
  including inherited interface declarations
- Contextual PHP refactor action to add an import-aware `#[Route]` attribute to
  public controller methods, with a generated path and route name
- Go-to-definition from intermediate segments of positional or named PHP
  `#[Route]` paths to indexed parent and descendant routes sharing that prefix
- Route completion, navigation, hover, diagnostics, typo fixes, and Find
  References in exact Twig `_route` equality, `same as`, and membership
  comparisons; prefix checks remain intentionally unvalidated
- Reverse route lookup from static Twig anchor/form URLs and project symbols,
  including absolute/protocol-relative URLs, query/fragment normalization,
  concrete placeholder segments, and useful partial request paths
- Route-path completion and reverse navigation in JavaScript/TypeScript
  `fetch()`, Axios, `Request()`, `url`, and Axios `baseURL` contexts
- Portable Symfony Endpoints support: route workspace symbols include the
  normalized HTTP method, path, and controller, while PHP, YAML, and XML route
  declarations show inline endpoint code lenses that navigate to the resolved
  controller action; PHP `Request::METHOD_*` constants are evaluated natively
- Workspace symbols include Symfony services and container parameters, routes
  and concrete route URLs, controller actions, commands, Twig
  templates/blocks/macros/extensions, Twig/Live
  Components, and translation domains/keys
- A structured route analytics request correlates route sources, normalized
  methods and URLs, resolved controller locations, and rendered Twig
  templates, with route/controller/URL/Ant-glob filters; `Symfony: Browse
  Routes…` exposes the catalog as a searchable command-palette navigator
- Local Symfony profiler analytics discover modern `var/cache/*/profiler` and
  legacy `app/cache/*/profiler` indexes, read bounded raw or gzip profile data,
  and correlate recent requests with routes, controller locations, static and
  runtime Twig templates, rendered Symfony UX Twig
  Components, and sent-mail subjects. Runtime components navigate to their PHP
  class or anonymous template; mail results open the matching profiler mail
  panel when an absolute profiler URL is available. URL/hash/controller/route
  filters are available through the structured request; `Symfony: Browse
  Profiler Requests…` provides a searchable, filesystem-only editor surface
- Routing-resource navigation and code lenses for scalar or
  `{ path, namespace }` YAML imports, XML `<import>` elements, and typed PHP
  `RoutingConfigurator::import()` calls; direct files, recursive
  attribute/annotation directories, `**` globs, and brace alternatives resolve
  to exact matching files, while imported controller/route files link back to
  every persisted import declaration; legacy `@Bundle/...` paths resolve
  through the cached PHP `BundleInterface` subtype graph
- Resource-value completion in block/flow YAML, nested YAML `resource.path`,
  XML imports, and typed PHP configurator imports; suggestions include files
  and folders relative to the current config plus files under each bundle's
  legacy/modern config and controller directories

### Symfony Configuration

- Persistent configuration-root discovery from modern and legacy
  `getConfigTreeBuilder()` implementations
- Root-key completion, exact PHP declaration navigation, and related code
  lenses in top-level and `when@environment` PHP arrays and YAML mappings
- Bundle and directory-scoped `resource` completion for YAML/XML configuration
  imports, preserving quoted and incomplete values with exact replacement edits
- Go-to-definition and related code lenses for relative or globbed PHP
  `imports[].resource` and YAML `resource:` files

### Symfony Project Scaffolding
- `Symfony: New File…` is available from the command palette and folder
  context menu for Console commands, controllers, Twig extensions,
  compiler passes, kernel tests, web tests, and YAML/XML/PHP service
  configuration files
- PHP namespaces are derived from the most-specific Composer PSR-4 mapping;
  command names reuse indexed project prefixes, and Symfony/Twig feature
  detection selects invokable, attribute, property, or legacy templates
- Generated PHP, YAML, and XML is checked by the native parsers, target
  collisions and workspace escapes are rejected, and the editor applies each
  file as an atomic workspace edit

### Shopware DAL Entity Designer

- `Shopware: New File…` → `DAL Entity / Mapping / Extensions` opens a visual
  designer for new and indexed plugin entities, mapping definitions, entity
  extensions, bulk entity extensions, ordered fields, relations, and indexes
- One preview drives the definition, entity, collection, service registration,
  Shopware migration, and a full-plugin schema snapshot committed below
  `src/Resources/shopware-lsp/schema/`
- Existing definitions are imported through the native PHP CST. Unknown field
  expressions are locked and preserved; custom definition/entity members are
  retained, and customized managed accessors stop the rewrite safely
- The designer targets schema-owning class-based definitions. Shopware's
  attribute-generated definitions, attribute-only `SerializedField`, dynamic
  custom-entity templates, and non-owning derived sales-channel definition
  views are deliberately outside this workflow
- Class-level definition behavior is typed as well: aggregate
  `getParentDefinitionClass()` links, explicit `isVersionAware()` overrides,
  literal `defaultFields()` and `getBaseFields()` overrides, and
  restrict-delete metadata property sets round-trip through the designer.
  Base fields feed entity accessors, relation metadata, snapshots, and
  migrations; an empty default-field override intentionally disables the
  framework's implicit timestamp fields
- Definition `since()`, `getDefaults()`, `getChildDefaults()`, and
  `getHydratorClass()` hooks are editable for parent and applicable translation
  definitions. Non-literal implementations are shown as locked methods and
  must be preserved exactly by VS Code, MCP, and other clients
- Mapping mode generates a `MappingEntityDefinition`, service registration,
  join table migration, and snapshot without creating entity or collection
  classes. Standalone or associated foreign keys can form composite primary
  keys. Unlike normal definitions, mapping definitions have no implicit DAL
  timestamps, but explicit created/updated timestamp fields remain available
- Extension mode targets an indexed definition and generates an
  `EntityExtension` registered with `shopware.entity.extension`. Shopware only
  accepts associations, reference-version fields, runtime fields, and foreign
  keys paired with an association from the same extension. To-one relations
  therefore migrate their paired foreign-key columns with `ALTER TABLE`, while
  scalar additions are runtime and association-only extensions generate no SQL. The
  generated compatibility methods follow the plugin's Shopware target: 6.7+
  uses `getEntityName()`, while older targets also receive
  `getDefinitionClass()`. Extension indexes can combine contributed columns
  with verified physical columns from the indexed target; each index must own
  at least one contributed foreign-key/reference-version column so multiple
  extensions remain separable
- Bulk-extension mode generates one `BulkEntityExtension` registered with
  `shopware.bulk.entity.extension`. It manages any number of indexed targets;
  every target keeps an independent field list, verified target metadata, and
  owned indexes. The preview merges all target-table changes into one atomic
  migration and snapshot, while association-only targets intentionally produce
  no SQL
- Existing `EntityExtension` classes round-trip structured `extendFields()`,
  all supported literal `modifyFields()` flag additions/removals, and
  `extendProtections()`. Custom method bodies are preserved as locked source
  instead of being partially rewritten
- The field model covers scalar, backed PHP enums, JSON/list/object/blob, automatically
  persisted DAL timestamps, auto-increment and version fields, primary flags,
  reference versions, and owning or inverse to-one/to-many associations.
  Version-aware relations emit composite foreign keys and indexes automatically
- Shopware 6.6.10+ `EnumField` declarations retain the constructor enum case,
  resolve the enum's `string` or `int` backing type through the shared PHP
  semantic index, generate enum-typed entity accessors, and use the matching
  physical SQL type. Unbacked, missing, or mismatched enum declarations are
  rejected before preview can be applied
- A hierarchy field atomically generates Shopware's `ParentFkField`,
  `ParentAssociationField`, and `ChildrenAssociationField` bundle. When the
  entity is version-aware it also owns `parent_version_id`, the composite
  self-reference, and its index; deleting a parent cascades to its children
- Inheritance-aware definitions build on that hierarchy and generate
  `isInheritanceAware()`. Stored fields, associations, and translated facades
  expose typed `Inherited` metadata, while inverse associations support
  `ReverseInherited`; these flags do not create database migrations
- Many-to-one and one-to-one associations preserve and expose Shopware's
  `autoload` option, including the different native constructor defaults
- Stored fields, translated facades, associations, and hierarchy components
  expose typed `WriteProtected` metadata with optional allowed write scopes;
  dynamic custom scope expressions remain preserved as raw flags
- Scalar fields can be marked as translated. The same atomic preview then
  creates or updates the parent `TranslatedField` facade and translations
  association, the companion translation definition/entity/collection, both
  service registrations, and the translation table. Version-aware parents use
  the required parent-ID/version-ID/language-ID composite key and cascading
  foreign keys. Existing translation bundles are imported and rewritten with
  custom members preserved. Named normal or unique indexes can target either
  the parent table or generated translation table independently
- A selected-field inspector exposes type-specific limits, integer ranges,
  search ranking, relation delete behavior, mapping columns, and backfill SQL.
  Relation and index columns use indexed choices, and validation is attached to
  the affected field instead of only appearing in the file preview
- Required columns use an explicit existing-row backfill before becoming
  `NOT NULL`; version fields use Shopware's live-version ID. Primary-key and
  named JSON-check changes are rebuilt explicitly during schema edits
- Snapshot history is a content-addressed DAG. The designer handles baseline
  import, explicit branch reconciliation, manual-drift adoption or migration,
  explicit column create-versus-rename decisions, and technical entity/table
  rename decisions. Accepted table renames use `RENAME TABLE`, preserve data,
  and rebuild generated index, foreign-key, and JSON-check names safely
- Snapshot format v2 stores only physical database state: technical entity and
  storage names, columns, indexes, primary keys, and foreign keys. PHP classes,
  namespaces, properties, flags, associations without storage, and opaque PHP
  expressions stay in live indexed source, so moving a definition does not
  create schema drift
- Unapplied drafts survive webview reloads, unsaved PHP buffers participate in
  import and rewrite analysis, and a changed snapshot head forces a reload
  instead of silently rebasing a pending schema edit
- Destructive changes require confirmation. All generated DDL—including drops
  and narrowing changes—runs from `MigrationStep::update()`; the generator does
  not create or use `updateDestructive()`
- JSON snapshot diagnostics validate IDs, ancestry, migration hashes, branch
  reconciliation, and PHP-definition drift, so the same checks run in the
  editor and through the CLI `check` command

### Generated Administration Modules

- A plugin describes its Administration modules in
  `src/Resources/shopware-lsp/admin-modules.yaml`; `modules.<name>.entity`
  is a complete description. List page, detail and create page, routes,
  navigation, roles and snippets are derived from the entity definition
- On the class of an entity definition, `Shopware: Add Administration
  module <name> for <entity>` adds the entity to the description of its
  plugin and creates the file when it is missing. It runs the client command
  `shopware.addAdminModule`; other clients call
  `shopware/admin/module/describe`. An agent describes and generates in one
  call with the MCP tool `shopware_admin_module`
- Completion in the description: the entities of the plugin after
  `entity:`, the properties of the entity below `columns` and `fields`, the
  locales, and the icons of the installed Meteor icon kit after `icon:`, in
  block and flow mappings. The keys and fixed values are
  left to the [JSON schema](../crates/shopware-adminmodule/schema.json) and
  the YAML language server of the editor
- `shopware.admin_module.outdated` reports a module that is not generated
  yet or differs from its description, on the module name; the quick fix
  `Shopware: Generate Administration modules` writes, updates and removes
  the files as one validated workspace edit, including the import in
  `main.js`
- `shopware.admin_module.invalid` reports unknown keys, fields the entity
  does not have, a field in two cards and a field without an input, on the
  key that is wrong
- Generated files live in `module/<name>/generated/`. Adjustments are made
  in the description, with `Shopware.Component.override` and the Twig block
  around every card and field, or by taking a page over with
  `managed: false`
- The format and every derivation rule are in
  [`admin-modules.md`](admin-modules.md)

### PHP Semantic Intelligence

**Extract Method / Function** (`refactor.extract`) moves selected consecutive
statements into a private class method or a function in the same namespace.
A caret selects its containing statement, including statements inside nested
blocks. The action derives input parameters, preserves writable inputs through
reference parameters, and restores multiple outputs with destructuring.
Conditionals, loops, switch statements and early returns are supported when
their control-flow targets remain valid after extraction. Static methods use a
private static helper and a `self::` call. Generated parameters remain untyped
to avoid introducing additional coercions.

Existing source, inherited methods, trait methods and namespace functions
participate in name collision checks. Unknown ancestors withhold the action.
Simple string interpolation supplies variable inputs, and multiline string
contents are preserved exactly during reindentation. Locals that may retain
objects are kept in the caller so their lifetime is not shortened.

**Extract Variable** replaces a selected expression with a fresh `$extracted`
local. An empty selection chooses the smallest supported expression at the
caret. When a preceding assignment is safe, it is inserted before the statement.
In arguments, conditional branches, loop headers and other order-sensitive
positions, the assignment stays at the original evaluation point as
`($extracted = expression)`. This preserves short-circuiting and evaluation
frequency. Calls used directly as arguments require a resolved non-reference
return; unresolved or reference-returning calls remain unavailable there.

A separate **Extract variable '$extracted' (all N occurrences)** action shares
pure expressions across consecutive statements or within one argument list.
It stops at writes to an input, calls, control-flow boundaries or other
uncertain effects. Comments in later occurrences prevent their replacement.

Both actions add numeric suffixes to avoid name collisions; use ordinary
rename afterward to choose another name. Edits preserve comments, indentation,
literal contents, line endings and the current document version. LSP, CLI and
MCP share the same analysis and validated rewrite plans. CLI `lsp codeaction`
accepts `--end-line` and `--end-column`; MCP code-action tools accept `endLine`
and `endColumn`. Endpoints are exclusive, one-based UTF-16 positions; omitted
endpoints retain caret behavior. List actions first and use their exact titles
when applying through MCP.

Cases requiring unsupported scope or reference analysis still withhold the
action: dynamic symbol-table operations, generators, moving closures or
anonymous classes, executable string interpolation, reference returns,
exception-handling regions, and jumps targeting an outer loop outside the
selection. Extract Method does not extract trait or anonymous-class methods.
A newly introduced variable that would be undefined on a continuing path
cannot be exported. Early-return selections that create locals potentially
holding objects are withheld when their lifetime cannot be preserved.
Disabling the PHP domain or selecting the framework
presentation profile disables both PHP refactorings.

On a concrete class or enum, **Implement missing methods** generates all
missing interface and abstract methods for `php.abstract`. Replace the
throwing bodies with real implementations. This action is explicit and
excluded from Fix All and `check --fix`. It skips conflicting contracts and
defaults it cannot safely copy into the new scope.

For a `match` on a single enum, **Add missing match arms** inserts one
`throw new \UnhandledMatchError()` placeholder per missing case. Replace each
placeholder with the intended result. A default arm or a dynamic condition
prevents this check. **Remove duplicate match arm** is available for a repeated
literal or enum case when the whole arm can be removed without losing comments.
Both actions require explicit selection and are excluded from Fix All.

PHP compares match conditions strictly. For example, `'1'` cannot match an
integer subject. For a backed enum, `php.enumValue` warns when a literal
passed to `from()` matches no known backing value. It leaves `tryFrom()`
alone so callers can test input and handle `null`.

In PHPUnit tests, completion inside `$mock->method('…')` and
`$mock->expects(…)->method('…')` suggests methods of the mocked type.
Definition, hover, references and rename follow literal method names on
unambiguous PHPUnit mocks and stubs. Dynamic expressions are left alone.

`#[DataProvider]`, `#[DataProviderExternal]` with a class constant and local
`@dataProvider` annotations link to the provider. The attributes support
method name completion. The `php.phpunitDataProvider` diagnostic checks for
missing and non-public providers and requires static methods for attributes
or when Composer identifies PHPUnit 10 or newer. Yielded data sets in the
same file show the consuming test's parameter names as inlay hints.

Accepting a class completion adds its `use` declaration, or writes the class
fully qualified when its short name is taken. Global classes get a leading
backslash inside a namespace. In a `use` declaration, completion inserts the
class to import. A class that is used without its import gets an
**Import 'Vendor\Package\Order'** quick fix on `php.undefined`, one for each
class of that name: classes of the same Composer package first, deprecated
classes last, up to ten.

Unused namespace imports produce `php.unusedImport` hints with an unnecessary
tag and a lazy **Remove unused import** quick fix. The `php.imports`
inspection accounts for aliases, separate class/function/constant namespaces,
PHPDoc types, and legacy annotations. It uses the current unsaved snapshot and
skips documents with syntax errors.

**Organize Imports** (`source.organizeImports`) removes unused imports and
sorts contiguous import blocks by class, function, and constant, then name.
Comment-free groups expand to one import per line; comments remain in place
and form sorting boundaries. Suppressed imports are retained. The action is
available through LSP and the production CLI/MCP code-action tools, including
when the diagnostic rule is disabled. Disabling the PHP domain or using the
framework presentation profile disables both features.

Configure the hint with `diagnostics.rules.php.unusedImport` (for example
`warning` or `off`), or disable the inspection with
`diagnostics.inspections.php.imports: false`. Inline
`@noinspection php.unusedImport`, `PhpUnusedAliasInspection`, and
`PhpUnusedImportInspection` suppressions are also recognized. MCP diagnostics
use the project severity threshold by default; request `severity: hint` to
include these hints.

Inside a function, method or closure, `php.uselessVariable` flags a local
assignment immediately followed by a return of the same variable. The
**Return expression directly without '$result'** quick fix turns
`$result = build(); return $result;` into `return build();`. It preserves
unrelated comments between the statements. Set
`diagnostics.rules.php.uselessVariable` to `off` to disable the hint, or run
`shopware-lsp check --only php.uselessVariable --fix src` to apply it.

- Native lossless PHP 8.x CST, including PHP 8.4 asymmetric visibility and
  property hooks, heredoc/nowdoc, attributes, enums, traits, closures, match,
  and alternative control-flow syntax
- Workspace-wide symbols, lexical scopes, imports, references, inheritance,
  trait members, promoted properties, and unsaved-document overlays
- Native and PHPDoc types: unions, intersections, generics with variance and
  bounds, array/list/object shapes, callable signatures, literals,
  `class-string`, `self`, `static`, and `parent`
- Flow-sensitive local inference for assignments, branches, loops,
  `instanceof`, null checks, assertions, arrays, calls, and chained members
- Generic constructor/method inference, named and variadic argument checking,
  return checking, override compatibility, and abstract-method validation
- PHP completion, hover, go-to-definition, references, signature help, rename,
  and diagnostics
- In Shopware DAL filter constructors, the first positional argument or a
  named `field` argument accepts a literal field path. In
  `new EqualsFilter('product.manufacturer.name', $value)`, completion edits
  just the current segment. Hover and Go to Definition resolve the entity,
  association and field individually. When the repository is unknown, a
  path such as `manufacturer.name` narrows to a unique association target
  or to the only target declaring the selected field. Single fields without
  a known owner fall back to a search across indexed definitions.
  Concatenated, escaped and interpolated paths are skipped.
- PHP Criteria support completion, hover and Go to Definition in
  `$criteria->addAssociation('manufacturer.media')`, `addAssociations([...])`,
  `getAssociation('manufacturer')` and `addFields(['id', 'manufacturer.name'])`.
  Association methods suggest only associations. Paths are relative to the
  receiver, so `$criteria->getAssociation('manufacturer')->addFields(['name'])`
  selects the manufacturer's name. Named arguments work too.
- Value completion in `EqualsFilter` and `EqualsAnyFilter`, including their
  negated forms, uses the resolved field's backed enum, DAL choices or
  boolean type. For a media repository, `new EqualsFilter('aiOrigin', '')`
  offers `ai_generated` and `ai_modified` inside the quotes. Named arguments
  and individual list entries work too. Documentation-only choices appear
  as suggestions without restricting which values you can use.
- `shopware.dal.invalid-filter-choice` checks equality filters against the
  field's backed PHP enum or strict DAL choices. For example, in a query
  passed to `EntityRepository<MediaCollection>`, the quick fix for
  `new EqualsFilter('aiOrigin', 'ai_generatd')` replaces the value with
  `'ai_generated'`. This also works in Administration `Criteria.equals`
  and `Criteria.equalsAny`. Each literal list member is checked separately.
  Numeric strings can match numeric choices. The check skips ambiguous
  paths, dynamic inputs, nulls, incomplete sets and documentation-only lists.
- `shopware.dal.missing-required-field` checks the rows PHP passes to a
  repository as array literals. `$taxRepository->create([['name' => $name]], $context)`
  warns that `taxRate` and `position` are missing. `upsert()` is checked only
  when the row has no ID, because one with an ID can update a record. Values
  can be any expression, but the keys must be literal: rows held in variables,
  spreads and computed keys are skipped, and so are nested rows. The entity
  comes from the repository's collection type, its service binding or
  `$container->get('tax.repository')`, directly or through a variable or
  property assigned once. In VS Code, **Insert missing required fields** adds
  the keys and tabs through the values.
- `shopware.dal.unknown-field` warns about the first unknown segment of
  a literal path in a DAL filter or Criteria call. For example, in
  `new EqualsFilter('product.manufacturer.nmae', $value)`, the quick fix
  replaces just `nmae` with `name`. For unqualified fields such as
  `productNumber`, the server follows a typed Criteria parameter, a local
  variable or an inline Criteria passed to `search`, `searchIds` or `aggregate`
  in the same function. It reads the repository collection type (such as
  `EntityRepository<ProductCollection>`)
  or an explicit Symfony constructor binding (such as `product.repository`).
  If several definitions use the same entity name, a unique collection
  match identifies the definition. A service ID alone cannot distinguish them.
  Completion can also use a property or variable name like `$productRepository`.
  A name alone never triggers a warning or narrows navigation. Criteria method
  arguments require a confirmed repository for diagnostics. Filters can also
  use a known entity prefix or an unambiguous association target. Runtime
  properties and JSON keys are skipped.
- PHP document outlines group namespaces, classes, interfaces, traits, enums,
  functions, methods, properties (including constructor promotion), and constants
- Same-document PHP occurrence highlighting uses resolved symbol identities and
  distinguishes reads from syntactic writes
- PHP folding covers bodies, arrays, multiline comments/strings, import groups,
  and alternative control syntax; selection expansion follows the lossless CST
- These editor features use unsaved documents, respect their existing feature
  toggles, and defer to the host IDE in the framework-only presentation profile
- PHPDoc `#Class`, `#Interface`, and `#ClassInterface` parameter contracts
  provide kind-filtered, exact-edit class-name completion and declaration
  navigation plus kind-aware missing-reference diagnostics and typo fixes at
  function, constructor, and inherited method call arguments
- Context-aware `#` / `#[…]` attribute completion with conflict-safe imports
  for controllers, Console commands, and Twig extensions/components
- Context-aware Symfony `Response::HTTP_*` completion for
  `setStatusCode()` arguments and `getStatusCode()` comparisons
- Clickable PHP/Twig route-name inlays expose the resolved path beside static
  route usages, providing a portable equivalent of inline route folding;
  PHP calls are receiver-typed across controller helpers and
  `UrlGeneratorInterface::generate()`, and repeated same-file usages remain
  distinct Find References targets
- Typed Symfony HttpClient option completion, exact definition navigation, and
  hover for `request()` / `withOptions()` arrays, derived from persisted
  `HttpClientInterface::OPTIONS_DEFAULTS` constant metadata
- Type-aware Symfony Console helper-name completion, class navigation, and
  hover for `HelperSet::get()` / `has()` and `Command::getHelper()`, derived
  from persisted literal `getName()` returns on concrete helper classes
- Symfony 7.3 `#[AsCommand]` invokable-command diagnostics for missing/wrong
  `int` return types and non-integer exit codes, with a return-type quick fix
- Console command aliases from named or positional `#[AsCommand]` arrays,
  including literal `self::` / `static::` class constants, participate in
  completion, navigation, hover, diagnostics, and project symbols
- Run code lenses on class-level, method-level, and legacy PHP command
  declarations launch the workspace `bin/console` through the configured PHP
  executable; names come from the current unsaved native parse tree
- `Symfony: Run Console Command…` provides a searchable command-palette
  catalog with aliases, implementation targets, descriptions, arguments, and
  options from the persistent index, then reuses the same safe runner. The
  structured catalog also accepts Ant-style project-relative source-file
  filters and returns both exact file URIs and portable relative paths
- Contextual import-aware actions for adding supported Console input/output,
  cursor, style, and application parameters to invokable commands
- Composer PHP-version/autoload discovery, versioned runtime stubs, and
  framework inference hooks for Symfony and Shopware
- Native JSON validation and semantic coloring inside static, typed
  `JsonResponse::fromJsonString()` / `setJson()` PHP arguments, including
  imported aliases, subclasses, escaped double-quoted strings, and exact
  decoded-to-host diagnostic ranges
- Native structural validation and CSS-aware semantic coloring for static,
  typed DomCrawler `filter()` / `children()` and
  `CssSelectorConverter::toXPath()` selector arguments
- A native lossless XPath frontend structurally validates and semantically colors static,
  typed DomCrawler `filterXPath()` / `evaluate()` expressions, including
  axes, functions, element/attribute names, variables, strings, numbers, and
  operators with exact PHP host ranges

#### PHPUnit navigation

In the full PHP profile, click **Go to PHPUnit test** above a class or enum
to open its test. When multiple tests match, the lens lets you pick one.
Use **Go to tested class** on the test to jump back. The editor must support
the `shopware.openReferences` command and have code lenses enabled.

PHPUnit's `#[CoversClass]` takes precedence over the test's filename.
For example, `CheckoutSpec` can link to both `Cart` and `Price`.

```php
use App\Cart;
use App\Price;
use PHPUnit\Framework\Attributes\CoversClass;
use PHPUnit\Framework\TestCase;

#[CoversClass(Cart::class)]
#[CoversClass(Price::class)]
final class CheckoutSpec extends TestCase {}
```

Both classes link back to the test. The server resolves imported aliases,
named `className` arguments and literal fully qualified class strings. It
ignores dynamic expressions and unrelated attributes with the same short
name. The test must extend PHPUnit's `TestCase` directly or indirectly.

For conventional matches, the nearest Composer package supplies the PSR-4
mappings. For split packages such as Shopware Core, the workspace mappings
can also supply a match when they map the same class to the same file.
For example,
with `App\` mapped to `src/` and `App\Tests\` mapped to `tests/`,
`src/Service/Cart.php` matches `tests/Service/CartTest.php`. The server also
checks `Unit` and `Integration` subnamespaces under a general test mapping
and separately mapped test suites. Both declarations must match their paths.

If no test matches, put the cursor on the class name and select
**Create PHPUnit test 'CartTest'**. This creates an explicitly incomplete
test. When Composer identifies PHPUnit 10 or newer, the generated test
includes `#[CoversClass]`. Replace `testExample()` with a test of the class's
behavior. The action prefers a mapped unit suite, then a general test root.
It skips ambiguous
destinations and existing files. To preview the edit from the CLI, adjust
the position to the class name and add `-w` only when ready to write.

```bash
shopware-lsp lsp codeaction --kind refactor.rewrite --title "^Create PHPUnit test 'CartTest'$" --exec src/Service/Cart.php:5:14
```

The workspace settings `features.codeLens` and `features.codeActions`
control navigation and creation independently.

#### Moving PHP classes

Move one PHP file in an editor that sends `workspace/willRenameFiles`, or
preview the same changes from the project root before applying them.

```bash
shopware-lsp lsp move-class src/Order.php src/Domain/Purchase.php
shopware-lsp lsp move-class --write src/Order.php src/Domain/Purchase.php
```

With `App\` mapped to `src/` in Composer, this moves `App\Order` to
`App\Domain\Purchase`. The server updates the namespace, declaration, PHP
imports, resolved class references and common single-line PHPDoc types such
as `@param` and `@return`. It preserves aliases and can add `as Order` so
existing callers can keep the old short name. Review string references,
relative paths, Twig templates and XML or YAML service configuration separately.

The full PHP profile and `features.fileRename` must be enabled. Both paths
need unambiguous Composer PSR-4 mappings, including mappings in plugin
manifests. The source must declare a single namespaced class, interface,
trait or enum matching its path. The server skips vendor files, conflicting
destinations and batch moves. When it cannot plan edits the CLI stops,
but an editor may still move the file without updating references.

### PHP formatting
- Formatting to
  [PER Coding Style 2.0](https://www.php-fig.org/per/coding-style/): the
  whole document through `textDocument/formatting` and `shopware-lsp format`,
  a selection through `textDocument/rangeFormatting`. A selection is formatted
  line by line: the selected lines change, the others stay. A change that
  cannot stand without one outside the selection, such as the braces put
  around a body, takes the construct around it along. The style fixes the
  indentation at four spaces, so the editor's `tabSize` / `insertSpaces` and
  the `--indent-width` / `--use-tabs` flags do not apply to PHP.
- Layout: the header blocks of a file set apart by one empty line; braces of
  classes and functions on their own lines and of control structures on the
  line; `{}` for an empty class or function body; one statement per line;
  spaces around binary and ternary operators and after casts, none after
  unary ones; `fn(` and `function (`; attributes above what they describe.
- Lists (arguments, parameters, arrays, `use (…)`, grouped imports) stay on
  one line or, when the source splits them, hold one item per line with a
  trailing comma. One argument over several lines, such as a closure or an
  array, does not split its list. The arms of a `match` always stand one per
  line. A condition over several lines stands between `(` and `) {` on lines
  of their own, its boolean operators all at the beginning or all at the end
  of the lines. A method chain over several lines starts its first method
  on a new line too; chains, operators and ternaries on further lines are
  indented once. Heredocs start on the line of their statement, their lines
  indented once past it.
- Changes beyond white space, all without changing what the code does:
  keywords, native types, `true`, `false` and `null` in lower case; short
  casts (`(int)`); braces around every body; `elseif`; `new Foo()`;
  `new class` and `#[Attr]` without empty `()`, `new class ($a)` with a
  space, as a closure has after `function`; `[…]` for `array(…)`; a
  visibility on every method, property and constant (`var` and none are
  `public`); modifiers in order; one trait, one property and one import per
  statement; imports ordered classes, functions, constants, without a
  leading backslash; attributes that span lines in a block each; no closing
  `?>`.
- Lines over 80 characters, the length PER Coding Style recommends, are
  split at the outermost place that allows it: a list goes one item per
  line, a chain of calls one call per line, an expression one operand per
  line (the loosest operators first), a ternary on three lines, the
  interfaces of a class and the conditions of a `match` arm one per line,
  the expression of a short closure and the value after an `=` or `=>` to
  the next line. A line that offers none of these (one long string, a
  comment, the body of a heredoc, a long import or declaration) stays as
  it is: the style sets no hard limit. Shorter lines keep the line breaks
  the source has. `php.lineWidth: 120` in `.config/shopware-lsp.yaml`
  splits at the soft limit of the style only.
- `php.declareOnOpeningTag: true` in `.config/shopware-lsp.yaml` keeps
  `<?php declare(strict_types=1);` on one line where a file has it so, as
  Shopware writes it. PER Coding Style, the default, puts the opening tag on
  a line of its own.
- A template (markup outside PHP tags, `<?=`) keeps its lines and their
  indentation, which belong to the markup as much as to the PHP; the spaces
  inside each line are set, and keywords are lower-cased. The interpreter
  line of a script (`#!/usr/bin/env php`) is kept, and `$$name` and
  `${'name'}` keep their spelling.
- A document with syntax errors is left as it is. Every result is checked
  to hold the tokens and comments of the source before it is returned.
- Not changed, because a formatter cannot decide them: names
  (`StudlyCaps`, `camelCase`), one class per file, the nesting of compound
  namespaces, `// no break` comments, the order of parameters with default
  values, and nowdoc in place of heredoc.

### JSON, JavaScript, TypeScript, CSS and SCSS formatting
- Whole-document formatting through `textDocument/formatting` and
  `shopware-lsp format` with [Biome](https://biomejs.dev)'s formatters
  (`.json`, `.js`, `.mjs`, `.cjs`, `.jsx`, `.ts`, `.mts`, `.cts`, `.tsx`,
  `.css`, `.scss`). The indentation follows the editor's `tabSize` /
  `insertSpaces` options. The rest follows Shopware's Prettier configuration:
  a line width of 125, single quotes in scripts and styles, and trailing
  commas.
  JSON objects and arrays have one member per line, the way Composer and
  npm write them, and comments and trailing commas are read in every JSON
  file. A document with
  syntax errors is not formatted.
- `crates/format` parses the document with Biome's parser for this purpose
  only; every other feature keeps reading the server's own syntax tree.

### Twig Template Support
- Twig resolves both operands of `price-discount` independently. Hyphenated
  HTML tags, Vue directives and attributes keep their full names.
- Inline `#` comments in arrays, hashes and calls preserve element types and
  argument positions. Escaped backslashes in `replace({'\\': ''})` leave the
  closing quote intact, so analysis continues through the rest of the script.
- Nested hashes can use adjacent closing braces. In
  `{% set data = {total: 1, page: {item: product}} %}`, completion follows
  `data.page.item` back to the product. Compact expressions such as
  `{{ {page: {item: product}}}}` keep the final `}}` as the output delimiter.
- In Shopware app scripts, the hook folder under `Resources/scripts/`
  normally determines the PHP type of `hook` and which facades appear under
  `services`. For example, in `product-page-loaded/main.twig`, completion,
  hover and Go to Definition follow `hook.page.product` and
  `services.repository.search()` into the indexed Shopware PHP classes.
  Variables assigned with `set` keep their inferred types.
- An indexed PHP app record can register a different hook for a specific
  script. The server matches a static `path` based on `__DIR__` and literal
  `name` and `hook` entries in `scripts`. Conflicting registrations have no
  single inferred hook. In Composer test roots, app scripts also participate
  in indexed references. Both `hook.page.states` and `hook.getPage.getStates`
  resolve to the PHP getters. The indexed Shopware `Debug` class supplies
  completion and navigation for `debug.dump()`.
- With `shopware.appScripts` and `symfony.routes` enabled,
  `services.response.redirect('frontend.detail.page', {'productId': productId})`
  uses the Symfony route catalog. Complete a route name or parameter key,
  jump to the route from either one, or hover the route name for its path.
  Static route names participate in Find References and the existing missing
  route and deprecated controller checks. Dynamic names and calls on a
  locally assigned `services` variable are skipped.
- Route generators in PHP, Twig and App Scripts check literal parameter
  maps against required path placeholders. An unambiguous typo gets a rename
  fix that preserves the value. The fix for missing keys inserts same-named
  variables for review. Extra query parameters are allowed. Dynamic keys,
  unpacked arguments and ambiguous routes are skipped.
- In `services.response.render('@Demo/storefront/card.html.twig', {title: title})`,
  complete the view name, jump to its template or find references to it.
  The `view` argument also works by name. A missing static view is reported
  by `twig.template.missing` for scripts in scanned directories. Scripts in
  excluded directories such as `tests/` can still navigate to indexed views.
  Render calls use the public Twig catalog,
  including Storefront overrides of the same relative path. Imports and
  includes still use the app's private script directory.
  Computed view names and calls on a local `services` binding are skipped.
- Values passed to `services.response.render()` type the variables of the view.
  With `{% set result = services.repository.search('product', {}) %}` and
  `services.response.render('@Demo/listing.html.twig', {products: result.entities})`,
  `{% for product in products %}` in `listing.html.twig` completes
  `product.productNumber` and hover names `ProductEntity`. The `parameters`
  argument also works by name or through a variable assigned once. Other
  script variables stay private to the script. Unsaved scripts count, and a
  computed map or a map with dynamic keys supplies no types.
- An endpoint that discards the result of `services.response.redirect()`,
  `json()` or `render()` gets a warning. The quick fix passes the response to
  `hook.setResponse()`. A variable read by other code can escape and is left alone.
- `services.config.app('enabled')` completes short keys from the owning app's
  `Resources/config/config.xml`. Hover shows field metadata and Go to Definition
  opens the XML declaration. `app_script.unknown-config-key` skips computed
  keys, global `config.get()` calls and apps without known fields. This lookup
  requires `shopware.appScripts` and `shopware.systemConfig`.
- `app_script.unknown-entity` checks literal entity names on repository and
  store searches and on writer `upsert`, `delete` and `sync` calls. Both name checks
  offer a replacement for a unique close match. A misspelled entity name
  does not offer a manifest permission fix.
- `app_script.permission-missing` checks `services.repository` reads against
  the owning app's `manifest.xml`. For example, a filter on `manufacturer.name`
  can require read access to `product_manufacturer` as well as `product`.
  The quick fix adds the missing read permission. Explicit associations,
  nested criteria and entity aggregation targets use the indexed DAL model.
  Shopware grants access to entities the app declares in `Resources/entities.xml`.
  Structured CRUD permissions and raw read grants also count. Store API calls,
  writer calls and projection lists are skipped by this read check.
  `services.config.get(key)` requires `system_config` read access even for a
  dynamic key. Use `services.config.app('enabled')` for an app's own settings.
- `app_script.write-permission-missing` checks literal targets of
  `services.writer.delete()`, `upsert()` and `sync()`. A delete needs delete
  permission. An upsert can insert a new record even when the payload has an
  ID, so the check reports a missing grant only if the app lacks both create
  and update. The two quick fixes are separate choices. Select the grant the
  app needs. Apps doing both operations need both permissions. Direct writes
  to a translation use permissions on its parent entity.
- `app_script.invalid-sync-operation` checks each complete `writer.sync()`
  operation for `entity`, `action` and `payload`. The action must be `upsert`
  or `delete` and the payload must be a non-empty collection. A quick fix can
  correct a misspelled action. Named batches and unambiguous local variables
  are supported. Computed keys and uncertain bindings are skipped.
- With `shopware.appScripts` and `shopware.dal` enabled, writer payload
  keys support completion, hover and Go to Definition. For example, in
  `{% do services.writer.upsert('product', [{manufacturer: {name: label}}]) %}`
  the `name` key refers to the manufacturer. Completion omits keys already
  supplied. It follows literal rows through unambiguous local assignments,
  keyed association collections and `sync()` operations. The app's own
  `Resources/entities.xml` contributes camelCase properties, including
  foreign keys such as `productId`.
- In `upsert()` rows, including those inside `sync()`, request completion
  after a field's colon. For example, `active` offers `true` and `false`,
  `manufacturer` inserts `{}` and `categories` inserts `[{}]`. Both
  association snippets put the cursor inside the related row for field
  completion. For `EnumField` and static `Choice` lists, completion uses
  the indexed PHP backing values, including literal class constants.
  A new string gets quotes and an existing string keeps its delimiters.
  Integer cases stay numeric. Dynamic expressions and delete rows are skipped.
- `app_script.unknown-writer-field` flags unknown properties in literal
  `upsert()`, `delete()` and `sync()` rows. A quick fix replaces an unambiguous
  typo if the corrected key is unused. Dynamic targets, free-form JSON and
  rows shared between conflicting operations are skipped.
- `app_script.invalid-delete-field` warns when a delete row includes a known
  non-primary field. Only primary keys constrain the delete, including on
  mapping entities with composite keys. Completion offers those keys when the
  index identifies them.
- `app_script.missing-delete-key` lists the primary keys missing from each
  delete row. Shopware fills in version keys from the write context. The
  check skips dynamic rows and avoids repeating a suggested key correction.
- `app_script.invalid-writer-payload` checks that direct writes and sync
  operations receive a list of non-empty field maps. For example, use
  `{% do services.writer.delete('product', [{id: productId}]) %}`. When
  the payload is a single recognized row, the quick fix wraps it in a list
  at the call site. The outer sync batch can still use operation names.
- `app_script.invalid-writer-value` checks literal field values in
  `services.writer.upsert` and sync upserts, including nested associations
  and the owning app's custom entities. For example, `{active: 'false',
  stock: '3'}` on a product offers separate quick fixes to use `false`
  and `3`. Float fields also accept numeric strings. String and text fields
  expect strings. Pass a single map for a to-one association and a list or
  keyed collection of maps for a to-many association. The check follows
  unambiguous local assignments and leaves shared declarations unchanged.
  It skips null fields, computed expressions and free-form JSON.
- `app_script.invalid-writer-choice` checks PHP backed enums and strict
  `Choice` lists in upserts, including nested associations and `sync()`.
  For example, `media.aiOrigin: 'ai_generatd'` offers a correction to
  `'ai_generated'`. A product visibility of `15` is flagged when its
  indexed choices are `10`, `20` and `30`. The fix only changes a direct
  string literal with one close match and requires manual selection.
  Documentation-only lists such as `product.type` still offer completion.
  The check skips incomplete sets, dynamic expressions and nulls.
- `app_script.missing-required-field` checks top-level upserts that will
  generate a new ID, including upserts in `services.writer.sync`. For
  example, a new product with no `stock` gets a warning. A row with
  `{id: productId, active: true}` can update an existing product, so
  the check leaves it alone. A missing or literal `null` ID triggers
  the check only for entities with a single generated primary key.
  It respects known PHP and app XML defaults, child inheritance, owning
  associations and translations. Nested writes, computed keys and
  ambiguous targets are skipped. Completion puts missing inputs first,
  marks them **Required**, and keeps fields already in the row out of
  the list. In VS Code, choose **Insert missing required fields** on
  the warning and press Tab to fill in each value. This interactive
  action is excluded from Fix All and CLI automatic fixes.
- With `shopware.appScripts` and `shopware.dal` enabled, searches such as
  `{% set result = services.repository.search('product', criteria) %}`
  keep the search result's methods. In `{% for item in result.entities %}`,
  completion, hover and Go to Definition follow `item.productNumber` to
  the product entity. The same applies to `services.store.search()`,
  `foreach`, and direct iteration or `.first()` where Shopware supports
  them. Both facades use the indexed DAL entity class. Dynamic names
  and missing or ambiguous definitions keep the PHP return type. A fake
  definition in a `tests` or `Test` directory does not make an entity
  ambiguous when a real one exists.
- In app scripts, `services.repository` and `services.store` complete search
  criteria for `search`, `ids`, and `aggregate`. For example, in
  `{% set criteria = {filter: [{type: 'equals', field: 'manufacturer.name', value: 'Acme'}]} %}`
  followed by `{% set result = services.repository.search('product', criteria) %}`,
  typing `manufacturer.` offers fields of the manufacturer. This also works
  for inline criteria, nested associations, field lists, and sorting.
  Completion offers filter types and sort directions and skips keys already
  present in the same hash. It also shows which filter properties are
  required. For example, a `range` filter requires `field` and `parameters`,
  while `queries` and `operator` are optional for `multi`.
  The hook must provide the facade and the
  entity name must be a literal. A local hash used for different entities
  gets no criteria suggestions.
- Hover and Go to Definition follow individual segments in these criteria.
  In `manufacturer.name`, `manufacturer` opens the association in
  `ProductDefinition.php` and `name` opens the translated field in
  `ProductManufacturerDefinition.php`. Hover shows the field type and links
  to the PHP declaration, including fields added by entity extensions.
  Completion and navigation use unsaved Twig and PHP edits.
- `app_script.unknown-field` warns about the first unknown field or association
  in a literal criteria path. For example, the quick fix for
  `manufacturer.nmae` replaces just `nmae` with `name`. The inspection skips
  dynamic criteria, unresolved entities and keys inside runtime data such
  as `customFields`. It offers a fix only for a single closest match.
- The `shopware.app_script.criteria` inspection also checks filters and
  sorting in literal criteria, including nested associations. For example,
  `{type: 'equals', field: 'active'}` is missing `value`. An explicit
  `value: null` is valid for `equals`. The inspection accepts `AND` and
  `OR` for `multi`, and also `XOR` for `not`. Sort directions accept
  `ASC` and `DESC` in any case. The quick fix for `order: 'DECS'`
  replaces only the misspelling. Missing values are left for you to supply.
  Configure [each warning separately](inspections.md#shopwareapp_scriptcriteria).
- `app_script.invalid-filter-value` underlines invalid literals, including
  an array passed to `equals`, an empty list passed to `equalsAny`, or
  `false` in `parameters: {gte: false}`. For multiple values, choose
  `equalsAny` or `equalsAll` according to the intended match. The inspection
  also checks shorthand filters and requires non-empty interval strings
  for `since` and `until`. It skips computed expressions and leaves interval
  parsing to Shopware.
- For the Shopware 6.8 migration, the `twig.member.deprecated` quick fix
  changes `result.first` to `result.entities.first` in app scripts. Other
  supported reads include `elements`, `ids`, `getIds()`, `count`, `get(id)`
  and `map(item => item.id)`. Only the member name changes, so the original
  arguments and following accesses stay intact. The indexed PHP method must
  be deprecated on `EntitySearchResult` and available on the collection
  returned by `getEntities()`. Both signatures must accept the positional
  arguments. Named arguments, spreads and incomplete calls are skipped.
  PHP and Twig leave writes and calls that return a new search result for
  manual review. For example, `result.slice(0)` can expose `total` and
  `criteria`, while `result.entities.slice(0)` returns a collection.
- In repository filters, completion offers enum values, DAL choices and
  booleans for `equals`, `equalsAny`, `equalsAll` and shorthand maps. For
  example, inside `filter: {aiOrigin: ''}` on media, choose `ai_generated`
  or `ai_modified`. Editing `'first|second'` replaces only the value under
  the cursor. An empty multi-value argument starts a list.
- `app_script.invalid-filter-choice` checks literal equality filters
  against backed PHP enum values and strict DAL choices. It follows nested
  associations, shorthand filters and individual values in `equalsAny`
  and `equalsAll` lists, including pipe-separated strings. For example,
  `filter: {aiOrigin: 'ai_generatd'}` on media offers a quick fix to
  `'ai_generated'`. Only direct quoted values with a unique close spelling
  offer an edit. Dynamic values, nulls and partial matches are skipped.
- Inside `aggregations`, completion lists each type with its required
  properties. For example, selecting `terms` offers `name` and `field` as
  required and `limit`, `sort` and `aggregation` as optional. Use
  `sort: {field: '_count', order: 'DESC'}` to put the largest buckets first.
  Completion follows nested aggregations and filters. Hover and Go to
  Definition resolve their DAL field paths, including bucket sort fields.
  For `entity`, the `definition` value links to the indexed DAL entity.
- `app_script.invalid-aggregation-type` and `app_script.invalid-aggregation-value`
  flag unsupported types and invalid literal properties. Close spellings of
  types and histogram intervals get quick fixes. Missing keys use
  `app_script.missing-criteria-property`. Dynamic values are left alone.
- After `{% set result = services.repository.aggregate('product', criteria) %}`,
  `result.get('')` completes literal aggregation names from the criteria.
  Go to Definition on the name opens its Twig declaration. For a `terms`
  aggregation named `parent-ids`, `result.get('parent-ids').buckets` gives
  each loop item the indexed PHP bucket type. A nested aggregation is
  available through `bucket.result`. A `filter` exposes its inner result
  under the inner name. The same lookup works through `search(...).aggregations`
  and `getAggregations()` on both repository facades. Computed criteria,
  duplicate names and ambiguous assignments keep the PHP return type.
- Place the cursor on a result's `name` value or a literal `get()` argument
  to highlight the declaration as a write and the matching lookups as reads.
  Highlights, **Find References** and **Rename** follow aliases and shared
  criteria in the current script. Separate declarations with the same name
  stay independent. Rename preserves the quotes, skips computed lookups and
  declines a change if a list is ambiguous or the new name would collide
  with another aggregation or capture an existing lookup.
- `app_script.unknown-aggregation-result` warns when a literal lookup such as
  `result.get('parnet-ids')` has no matching result in that call's criteria.
  If `parent-ids` is the only close spelling, the quick fix replaces just
  the text between the quotes. Computed names, ambiguous assignments and
  lists with dynamic or duplicate names skip this check.
- Storefront templates follow struct extensions to the code that adds them.
  After a script runs
  `hook.page.addArrayExtension('cogiCategoryName', {categoryName: category.name})`,
  `page.getExtension('')` and `page.extensions.` complete the name, and
  `page.getExtension('cogiCategoryName').` completes `categoryName` with its
  inferred type. Go to Definition on the name opens the call in the script,
  and on `categoryName` the key in its hash, including nested hashes and
  unsaved edits. Hover lists every place that adds the extension.
  `addExtension()` and each entry of `addExtensions({name: value})` count
  too, also when the hash is a local variable. The same calls in PHP, such as
  those in event subscribers, work the same way, including names from a constant in
  the same class. Extensions of an unrelated struct are not offered, and
  computed names are skipped. Scripts require the `shopware.appScripts`
  domain. Diagnostics keep using the declared PHP return type, because other
  code can replace an extension at runtime.
- App script completion includes methods such as `hook.setResponse()`.
  In `store-api-*` scripts the `response` and `cache_key` blocks each get
  their own hook and services. Nested custom blocks inherit that context.
  The generated `@var services` annotation
  for `Shopware\Core\Framework\Script\ServiceStubs` still offers only the
  services available in that context. Explicit type overrides and local
  Twig bindings take precedence.
- The `shopware.appScripts` domain uses the project's indexed PHP hooks
  and factories. Unknown hooks skip service availability checks. The
  checks for unavailable services and missing manifest read permissions
  ignore examples in Twig comments and strings.
- App scripts resolve imports like
  `{% import 'include/helpers.twig' as helpers %}` inside their own
  `Resources/scripts/include/` folder. Path completion, macro completion,
  navigation and missing-reference diagnostics keep identically named
  helpers in different apps separate. Both `macro` and Shopware's
  `sw_macro_function` declarations work with `import` and `from`.
- In `{% foreach hook.page.products as key => item %}`, the key and item
  types come from the collection. Completion, hover, Go to Definition
  and rename follow both variables inside the loop. The `else` branch
  sees the outer scope. The formatter preserves `foreach`, `endforeach`,
  `break`, `continue` and `return`.
- When a script macro explicitly returns a value on every path, hover
  shows the type for that call. For example, if `helpers.pick(page)`
  ends with `{% return page.product %}`, completion on
  `helpers.pick(hook.page).` offers the product's members. Bare returns,
  fallthrough and unresolved return expressions leave the type unknown.
- Native whole-document Twig/HTML formatting through
  `textDocument/formatting`, using the current unsaved CST and the editor's
  `tabSize` / `insertSpaces` options. Templates below
  `Resources/app/administration` keep Shopware's flat Twig-block children;
  Storefront and ordinary Twig templates indent block children. Twig whitespace
  controls (`-` and `~`), comments, and whitespace-sensitive `pre` / `textarea`
  bodies are preserved. The line break that ends the file is kept, and added
  when the client sets `insertFinalNewline`. `shopware-lsp format` runs the
  same formatter from the terminal.
- Template path completion in Twig files (`extends`, `include`, `sw_extends`, `sw_include` tags)
- Template path completion in PHP files (`renderStorefront` method calls)
- Go-to-definition for template paths in Twig and PHP files
- `sw_include` and `sw_extends` diagnostics and navigation resolve the shared
  template path across indexed bundle views, independent of the requested
  `@BundleName` or plugin folder name, matching Shopware's template finder.
  Ordinary Twig tags and functions keep exact namespace lookup.
- Exact standalone PHP strings ending in `.twig` also navigate when their
  logical template exists; they remain excluded from usage indexing and rename
  so ordinary configuration strings do not create false semantic edges
- PHPDoc `#Template` parameter contracts provide exact template-name
  completion, multi-target definition navigation, missing-reference
  diagnostics, and typo fixes at matching call arguments
- Missing-template diagnostics for typed PHP render calls and explicit or
  convention-guessed `#[Template]` declarations, with typo
  replacements and safe standard `templates/` file-creation quick fixes
- Find References across static Twig tags/functions, PHP render calls, and
  explicit `#[Template]` mappings
- PHPDoc `@Template` annotations are ignored for Twig templates; generic
  `@template` tags remain available to PHP type inference
- Structured template-usage analytics correlate logical/physical template
  names with PHP controller actions and routes, include/embed/extends/import/
  use/form-theme edges, and Twig component composition; partial-name,
  project-relative path, and Ant-style target-file filters are supported, and
  `Symfony: Analyze Twig Template Usages…` provides an aggregate navigator
- Structured Twig component analytics aggregate attribute, service,
  compiled-container, and anonymous-template declarations with templates,
  typed/live/writable props, computed values, blocks, usages, exact locations,
  and ready-to-use HTML/function/composition syntax; `Symfony: Browse Twig
  Components…` provides the interactive navigator
- Static Symfony UX Live Actions in `live_action()` or
  `data-live-action-param` complete and navigate to inherited
  `#[LiveAction]` methods, expose typed signatures, participate in Find
  References, and report typos. Helper-hash and `data-live-*-param` arguments
  resolve `#[LiveArg]` aliases with duplicate-aware completion, exact PHP
  parameter navigation, typed hover, diagnostics, and syntax-correct fixes
- Symfony UX Live events emitted through PHP `emit()`, `emitUp()`, or
  `emitSelf()` and Twig `live#emit`/`live#emitSelf` attributes complete and
  navigate to inherited, repeatable `#[LiveListener]` declarations, expose
  typed listener signatures, participate in cross-language Find References,
  and report unknown events. Static payload keys resolve `#[LiveArg]` aliases
  with duplicate-aware completion, exact parameter navigation, typed hover,
  diagnostics, and typo fixes
- Structured template-variable analytics merge controller render contexts,
  inherited template input contracts, native `@var` annotations, workspace
  globals, and component props. Results include canonical PHP types, source
  provenance, and first-level Twig-accessible public fields, getter aliases,
  and methods with exact declarations; `Symfony: Analyze Twig Template
  Variables…` provides the interactive type/member navigator
- Bidirectional related-navigation code lenses from controller render calls to
  templates and route declarations, and from templates back to rendering PHP
  locations and their routes
- Native clickable document links for unambiguous Twig template references,
  routing imports, Symfony configuration resources, and configuration-root
  declarations; ambiguous/globbed targets remain available through
  multi-target definition navigation and code lenses
- Static Twig `controller()` class/service-action completion, definition,
  hover, diagnostics, Find References, cache restore, and bidirectional
  PHP-method/Twig-usage code lenses
- Clickable top-of-template `Variables (N)` inlays for controller-rendered
  Twig files. The picker exposes inferred PHP types and accessible members,
  navigates to their declarations, and inserts print, conditional, or
  collection-loop snippets at the current line
- Scope-aware `loop.*` completion with Twig 3's fixed keys and dynamic Twig 4
  members resolved from `Twig\Runtime\LoopContext`
- Twig `for` loops and filters infer keys and elements from PHP collections,
  including inherited PHPDoc `@extends` and `@implements` bindings. In
  `{% for section in cmsPage.sections %}`, hover on `section` shows its entity
  type and Go to Definition returns to the loop declaration. Completing
  `section.` offers `backgroundColor`, which navigates to
  `CmsSectionEntity::getBackgroundColor()` when `cmsPage` is a `CmsPageEntity`
- Hover on a variable or member to trace its **Origin**. For example,
  `section.backgroundColor` links to its PHP getter, the loop that binds
  `section`, the getter for `cmsPage.sections`, and the type declaration for
  `cmsPage`. **Possible callers** lists the PHP render sites and Twig
  arguments that can supply the value. Links follow unsaved edits in open
  Twig files and in the PHP files that define the indexed getters and render
  arguments. The trace follows a single chain through local assignments and
  calling templates. At a branch it links to the alternatives so you
  can continue in the relevant file. Each hover shows up to 16 steps.
- Local `set` variables show their inferred type and assignment on hover.
  Go to Definition follows the reaching assignments, including both sides of
  a complete `if`/`else`. Find References and Rename distinguish nested loop
  targets and local variables within one template. Renaming a shorthand
  hash value preserves the original key. Editors requesting inlay hints
  receive short type hints for assignments and loop targets in the visible range.
- Conditions narrow types in `if`, `elseif`, `else`, ternaries and the
  right side of `and` and `or`. For example, `item is instanceof('App\\Product')`
  selects the indexed PHP class and excludes it from a union in the other
  branch. A variable can be defined and still be null. Use
  `item is defined and item is not null` to check both. Reassigning the
  variable or shadowing it in a nested scope ends the guard.
- Template context follows indexed `include`, `sw_include`, `embed` and
  inheritance links and the response renders of app scripts, including
  unsaved callers, explicit `with` values and `only` boundaries. Inference follows up to three levels and eight callers
  per template. Known alternatives contribute a union. When only some
  callers supply a known type, completion, hover, Go to Definition and
  semantic highlighting use those callers. Diagnostics, Find References
  and Rename use caller inference only when every caller supplies a known type.
- In `storefront/element/cms-element-<type>.html.twig`, the server identifies
  `element` as a `CmsSlotEntity` through services tagged
  `shopware.cms.data_resolver`. It matches the literal or class constant
  returned by `getType()` and follows the object passed to the slot's
  `setData()` in `enrich()`. This includes objects created locally and
  results from typed loader methods. Completion and hover on `element.data`
  show the data class and resolver when both are known. This also works for
  plugin resolvers. If multiple resolver classes claim the same element
  type, the server leaves the mapping unresolved.
  For example, `element.data.product` in the product box points to
  `ProductBoxStruct::getProduct()` and supplies the product type to the
  included card templates.
- With the Administration domain enabled, CMS element templates also
  complete keys from the matching `registerCmsElement` call's `defaultConfig`.
  This covers `element.config`, `element.translated.config` and
  `element.fieldConfig.elements`, including local aliases. For example,
  hovering `element.translated.config.boxLayout.value` in the product box
  shows the string default `'standard'`. Go to Definition on `boxLayout`
  opens its JavaScript or TypeScript declaration. The server follows literal
  objects, local constant spreads and named imports of constant objects.
  Runtime values can differ, so these suggestions do not drive diagnostics
  or renames.
- In `storefront/block/cms-block-<name>.html.twig`, the Administration
  domain supplies static slot names and element types from `registerCmsBlock`. In
  `block.slots.getSlot('left')`, complete the quoted name, hover to see the
  default element or go to the slot key in JavaScript or TypeScript.
  After `{% set element = block.slots.getSlot('left') %}`, hover on
  `element` links to that registration. The default element guides
  `element.data` and config suggestions and appears first among matching
  `cms-element-` templates for an include using `element.type`. This also
  works when a single `set` assigns the template path before `sw_include`.
  Merchants can replace the element, so other matching templates remain
  available. Dynamic slot names and ambiguous assignments stay unresolved.
- Inside `{% if element.type == 'image' %}`, a CMS slot uses the image
  resolver for `element.data` and image settings for `element.config`.
  A literal type check takes precedence over the registered default.
  The opposite branch drops that default if the condition rules it out.
- Semantic highlighting distinguishes local `set` and loop variables from
  known template inputs and named include arguments (`parameter`). A type
  annotation alone does not establish that a name is a template input.
  Resolved PHP properties, getter aliases and methods carry the `phpMember`
  modifier. Registered CMS keys and their `source` and `value` members carry
  `cmsConfig`. For example, `section.backgroundColor` has a
  `property.phpMember` token and `element.config.boxLayout` has a
  `property.cmsConfig` token. A field backed by a PHP getter can have both
  modifiers. Editors retain the base token type and any `deprecated` or
  `readonly` flags. Colors depend on the theme. In VS Code, use selectors
  such as `property.cmsConfig:twig` and `property.phpMember:twig` in the
  `rules` of `editor.semanticTokenColorCustomizations`.
- For a computed include such as `'section-' ~ section.type ~ '.html.twig'`,
  hover, Go to Definition and Find References show possible indexed templates
  matching the fixed prefix and suffix within a directory. A single known
  string assignment narrows the candidates. Explicit callers take precedence
  over pattern matches for typing. File rename leaves computed paths alone.
- Literal hash keys support completion, hover and navigation back to a
  direct assignment. Shapes retain string keys across `merge`, `default`,
  `map` and `filter`, with filtered keys treated as optional.
- For an entity known to the Shopware DAL, `entity.translated.` completes
  indexed `TranslatedField` names. Hover uses the getter type when available.
  Go to Definition opens the field declaration. The existing
  `twig.member.missing` rule flags likely typos in translated keys.
- In the full profile, place the cursor on a local `set`, `for` or `foreach`
  variable to highlight assignments as writes and uses as reads. Highlights,
  Find References and Rename follow the same scope. For example, in
  `{% for section in cmsPage.sections %}`,
  selecting `section` includes its use in `section.backgroundColor` and
  skips a nested loop that declares its own `section`. You can also start
  from a shorthand hash entry. Renaming `color` to `accent` in `{color}`
  produces `{color: accent}` to preserve the key.
- Find References on a typed Twig attribute includes the PHP declaration
  when requested, PHP callers, and matching Twig usages. For an unambiguous
  member, Rename also works from Twig. Renaming `section.backgroundColor` to
  `backgroundTint` renames the getter to `getBackgroundTint` and preserves
  getter shortcuts in other templates.
- Native `{% types { variable: 'PHP\\Type' } %}` declarations with optional
  keys, class completion/navigation, persistent PHP references, typed member
  intelligence, loop-element inference, and `if`/`for` statement suggestions
- In the template receiving the data, choose **Generate Twig types from callers**
  from the editor’s refactoring menu. The action adds missing declarations for
  inputs the template reads, using indexed PHP renders and Twig callers such
  as `sw_include`, `include()`, `embed` and the `services.response.render()`
  calls of app scripts. It keeps existing declarations,
  comments and `@var` annotations. Local variables and globals are excluded.
  For example, if two callers pass a string `title` and only one also passes
  an integer `count`, the action proposes
  `{% types { title: 'string', count?: 'int' } %}`. Different known types form
  a union. Passing `null` adds `null` to the type, while omitting an input
  makes its key optional. Reads guarded everywhere by `is defined`, `??` or
  `default` also yield an optional key. Dynamic template names supply no
  type evidence, and opaque include maps or open PHP render contexts skip
  inference. The action skips templates with more than eight Twig
  call sites and appears only when it can infer new declarations.
- Include argument checks use the target template's top-level `{% types %}`
  declarations, including unsaved edits. For example, given
  `{% types { title: 'string', count?: 'int' } %}`, the call
  `{% sw_include 'card.html.twig' with {titel: name, count: '2'} only %}`
  offers to rename `titel` to `title` and pass `2` as an integer.
  `twig.include.typo` checks likely misspellings and `twig.include.type`
  checks known incompatible types. `twig.include.missing` checks required
  inputs on isolated calls (`only` or `with_context: false`) and can forward
  a compatible variable of the same name. These checks also support
  `include`, `embed` and `include()`. Dynamic maps and ambiguous targets
  are skipped. Local `@var` annotations never require callers to supply an input.
- In `include`, `sw_include`, `embed` and `include()` argument maps, completion
  lists required inputs first, then optional inputs, then inferred names.
  It shows declared types and documentation and skips keys already supplied.
  After the colon of a typed input, completion suggests compatible variables
  in scope, preferring a matching name. For example, inside
  `{% for section in cmsPage.sections %}`, a `section` input declared with
  the fully qualified `CmsSectionEntity` class name suggests the loop
  variable. Typing `section.` still offers its members. If the target
  declares `{% types { sectionBgColor: 'string|null' } %}`, completion
  suggests a local `{% set sectionBgColor = section.backgroundColor %}` first.
- Twig 3.29 documentation comments on output expressions, tags, blocks,
  macros, type declarations, assignments, loop targets, and macro arguments.
  `{## ... #}` / `{## ... ##}` construct documentation is available on hover;
  `## ...` binding documentation enriches `types` completion and hover plus
  persisted block and macro completion, hover, and signature help
- Twig `{# @var variable Type #}` and `{# @var Type variable #}` annotations
  support semantic highlighting and Go to Definition on PHP class names.
  In `{# @var items \App\Product[]|\App\Category[] #}`, select either class
  to jump to its declaration. Multiple annotations and PHPDoc-style
  `$variable` names are supported.
- Twig `{# @see … #}` completion/navigation for PHP classes and methods,
  controller service actions, logical templates, and safe workspace-relative
  files, including the legacy single-target comment syntax
- Persistent custom-operator indexing and context-aware completion for legacy
  `getOperators()` and Twig 3.21+/4 `getExpressionParsers()`, including named
  and positional aliases
- Interactive Twig parent-template selection and inherited block-override
  generation, with unsaved override exclusion and cursor-aware snippets
- Native indexing for `#[AsTwigFunction]` and `#[AsTwigFilter]` methods,
  including functions and filters on classes that no longer extend
  `AbstractExtension`; exact persistent Find References works from either the
  Twig symbol or its PHP callback, including node-class-backed symbols
- Persistent Twig tests from `getTests()` / `TwigTest`, legacy
  `Twig_SimpleTest` / `Twig_Test`, `node_class` registrations, and
  `#[AsTwigTest]`, with
  completion, PHP navigation, deprecation diagnostics, and exact persistent
  Find References in ordinary `is` / `is not` expressions, plus type and
  callable completion/navigation in `{% guard function|filter|test … %}` tags
- A structured Twig extension analytics request lists functions, filters,
  tests, and token-parser tags with callback classes/methods, typed optional
  parameters, usage signatures, deprecations, and source locations;
  `Symfony: Browse Twig Extensions…` provides an interactive source navigator
- Safe whole-document migration from local `TwigFunction`, `TwigFilter`, and
  `TwigTest` registries to method attributes, preserving options and partial
  dynamic registries
- Safe template file move/rename edits through `workspace/willRenameFiles`,
  preserving plain, `@Namespace`, and legacy `Bundle:dir:file` name styles
- Symfony `form_theme` and `block(..., template)` template references
- Inherited Twig block completion, multi-target go-to-definition, hover,
  diagnostics, and typo quick fixes for typed PHP `renderBlock()` and
  `renderBlockView()` calls, including named arguments
- Twig related-item code lenses for reverse includes/imports, extending
  templates, same-name overrides, ancestor blocks, and transitive block
  implementations, with open-document inheritance/block overlays
- Code lenses above a block that name the other extensions overriding it, such
  as "Also overridden by MollieShopware and SwagPayPal (without parent())", and
  open their overrides. An override without `parent()` can drop what other
  extensions add to the block. Every extension in the workspace counts, active
  or not. The lenses claim no order: it depends on the template priorities, the
  installed extensions and the theme. In the Administration, the lenses compare
  the `Component.override` templates and the `.override.vue` files of one
  component
- Twig filter and function completion with snippet support
- Deprecated Twig function/filter metadata from callable options and callback
  deprecation triggers, plus typed PHP member deprecations from PHPDoc or
  `#[Deprecated]`, with deprecated completion items, definition/hover, and hint
  diagnostics
- Low-noise missing-member diagnostics for typed Twig property/method chains,
  including getter aliases, constants, unions, and function/filter return
  types, while dynamic, collection-like, array, and magic-access receivers stay
  silent
- Call diagnostics for typed Twig variables: `product.price(context)` and the
  implicit call behind `product.price` are checked against the method Twig
  calls (`price()`, `getPrice()`, `isPrice()`, `hasPrice()`, in that order)
  for missing arguments and for arguments the parameter cannot accept, and
  `product.name()` is reported when `name` is only a property. Nothing is
  reported for receivers of unknown type or with a magic `__call`, for
  arguments of unknown type, or for spread and named arguments; scalars are
  only rejected by parameters that accept no scalar, as compiled templates
  do not use strict types
- Persistent modern and legacy Twig token-parser tags, with custom-tag
  completion, PHP go-to-definition, and opening/closing deprecation diagnostics
  from PHPDoc, `#[Deprecated]`, or `trigger_deprecation()`
- PHP enum completion/navigation/hover for Twig `enum()` and `enum_cases()`,
  including enum-kind validation, missing-enum diagnostics, and typo fixes
- Twig `constant()` completion, PHP navigation, typed/deprecated hover, and
  persistent cross-language references for namespaced global constants,
  class constants, enum cases, and object-relative constants
- PHP Find References and rename include persisted, type-resolved Twig
  property/method accesses, getter shortcuts, direct constants, `constant()`
  usages, enum cases, `enum()` / `enum_cases()`, `@var` class annotations, and
  `{% types %}` declarations
- Symfony UX Twig Component completion/navigation and prop/block intelligence,
  including semantic coloration for `{# @prop … #}` / `{# @block … #}`
  annotations plus mixed-syntax and invalid `_self` macro-import diagnostics
- Shopware plugin and bundle component discovery from indexed templates under
  `Resources/views/components/` and PHP classes with `#[AsTwigComponent]`.
  For example, `<twig:Example:Button:Primary />` resolves to the Example
  plugin's `Button/Primary.html.twig` and its matching PHP class without a
  warmed container. Explicit Symfony defaults take precedence. Literal
  `getTwigComponentNamespace()` overrides work directly, while dynamic
  overrides need compiled container metadata.
- Component prop completion, hover and go-to-definition on HTML attributes
  and direct keys in `component('Example:Card', {title: text})` and
  `{% component 'Example:Card' with {title: text} %}`. Completion skips
  keys already supplied and preserves existing values. Edits to props in
  open component classes and templates are visible in callers before saving.
  Dynamic component names and nested data maps are left alone.
- Component prop checks cover all three call syntaxes. Twig props without
  defaults and PHP `mount()` parameters without defaults are required.
  For example, `{% props label, active = false %}` requires `label`. An
  `@prop active bool` annotation lets the server suggest changing
  `active="false"` to `:active="false"`. Writable PHP properties also supply
  types. Embedded templates can inherit a prop from the surrounding
  context unless the component block uses `only`. A quick fix can forward
  a compatible variable or correct a unique
  typo such as `lable`. Other attributes may pass through to HTML. The checks
  skip dynamic maps, ambiguous targets and PHP components with a `PreMount`
  hook. Configure `twig.component.prop.missing`, `twig.component.prop.type`
  and `twig.component.prop.typo` individually under `diagnostics.rules`.
- Twig Component namespace, name-prefix, template-directory, and anonymous
  directory discovery from YAML and PHP root-array, `App::config()`, and
  `ContainerConfigurator::extension()` configuration; compiled-container
  component metadata overrides configured guesses, supports runtime-only
  components and dynamic template methods, and refreshes after cache warmup
- Icon name completion for `sw_icon` tags with pack selection
- Icon preview on hover for `sw_icon` tags (shows SVG preview inline)
- Diagnostics for missing icons in `sw_icon` tags

### Twig Block Versioning

- Tracks compatible SHA-256 block hashes across the complete `sw_extends`
  chain, including Storefront, vendor packages, themes, and custom extensions
- Detects outdated, deprecated, and safely resolvable removed upstream blocks;
  unresolved or missing dependencies do not produce false removal warnings
- Detects exact non-empty copies of the nearest resolved parent block and
  offers a lazy quick fix that delegates through `{{ parent() }}` while
  removing an obsolete version comment
- Adds or updates portable `{# shopware-block: hash@version #}` comments through
  typed, lazily resolved quick fixes that also work through MCP
- Offers the same add/update action contextually even when the optional missing
  comment diagnostic is disabled
- Shows historical diffs for changed Shopware core blocks and exposes upstream
  path, package version, hash candidates, and current status on hover
- Scaffolds a Storefront block override into a selected extension

The `twig.versioning.comment_missing` diagnostic is opt-in to avoid noisy
warnings in projects that do not use block comments. Enable it explicitly:

```json
{
  "version": 1,
  "diagnostics": {
    "rules": {
      "twig.versioning.comment_missing": "warning"
    }
  }
}
```

Set `domains.shopware.twigVersioning` to `false` to disable Twig block
versioning diagnostics, hover, actions, and commands as one feature domain.

### Assets, AssetMapper, Webpack Encore, and Vite
- Static `public/`/`web/` files, manifests, entrypoints, and Encore entries
- Twig `asset()`/Encore and typed PHP Asset `Packages` intelligence
- Named package discovery from Symfony YAML and XML/PHP service tags, plus
  inferred Shopware `@Bundle` packages
- Package-aware completion, navigation, references, hover, diagnostics, and
  typo quick fixes, including Shopware bundle and dynamic theme paths
- Persistent `importmap.php` and `assets/vendor/installed.php` module metadata;
  Twig `importmap()` entrypoint completion, target/declaration navigation,
  references, hover, diagnostics, and typo quick fixes
- Legacy Assetic `{% stylesheets %}` / `{% javascripts %}` blocks with native
  lossless parsing, direct file/bundle/directory/glob completion and
  navigation, missing-asset diagnostics, references, hover, and lazily
  refreshed compiled `@named_asset` formulas
- Persistent `vite.config.js`/`vite.config.ts` Rollup input discovery, including
  variable and spread-based entry maps; Twig `vite_entry_link_tags()` and
  `vite_entry_script_tags()` completion, target/config navigation, references,
  hover, diagnostics, typo quick fixes, and target-file related code lenses
- Tag-aware asset completion in Twig `<link rel="stylesheet">`, `<script>`,
  and `<img>` attributes, with extension filtering and automatic `asset()`
  insertion; static raw paths also support navigation, hover, references, and
  actionable typo diagnostics

### Project Symbol Search
- `workspace/symbol` navigation for Symfony services, routes and route URL
  matches, console commands, and translation keys
- Project-wide Twig template, block, macro, function, filter, and
  Twig/Live Component symbols

### Snippet Support
- Snippet completion in Twig, PHP, and JavaScript/TypeScript files
- Frontend snippets: `{{ 'key'|trans }}` (Twig), `$this->trans('key')` (PHP)
- Admin snippets in Twig expressions and executable Vue bindings such as
  `:label="$t('key')"`, plus JavaScript/TypeScript calls through component,
  root, injected-translator, and `Shopware.Snippet.t/tc` receivers; static
  module `title`, `description`, and navigation `label` keys share the same
  completion, navigation, hover, diagnostics, and preview support
- Go-to-definition for snippet keys (shows all locale variants)
- Hover support showing all available translations for a snippet key
- Diagnostics for missing snippets in Twig and JavaScript/TypeScript files
- Code actions to create snippets from diagnostics or text selections
- Snippet files are compared with the main language file beside them
  (`en.json`, else `en-GB.json`): missing keys, unknown keys, and values of
  another type are reported. The quick fix `Add all missing snippets from …`
  adds every missing key of the file at once, in the order and nesting of the
  main file and with its text as the value to translate; existing keys and the
  file's indentation are kept
- On the main language file, the code action `Add missing snippets to …`
  does the same for every other locale file beside it in one workspace edit,
  from the main file as it is in the editor, saved or not

### Symfony Translation Support
- Catalog-backed key/domain completion, navigation, hover, diagnostics, typo
  actions, and placeholder completion in typed PHP and Twig translation calls
- `refactor.extract` support for static Twig text and HTML attribute values;
  the editor prompts for the key, active/default domain, and locale files while
  the server safely updates YAML or XLIFF catalogs
- PHPDoc `#TranslationKey` and `#TranslationDomain` parameter contracts provide
  exact completion/navigation, missing-reference diagnostics, and typo fixes;
  key contracts read a sibling domain contract, including named arguments, and
  otherwise default to `messages`

### Route Support
- Route indexing from PHP attributes, fluent PHP `RoutingConfigurator`
  definitions, YAML, and Symfony XML; fluent routes include local aliases,
  inherited path/name prefixes, controller/default targets, and HTTP methods
- Bidirectional related navigation and go-to-definition for YAML, XML, and PHP
  routing imports, including nested YAML resources, recursive controller
  directories, deterministic glob or brace-pattern matches, multiple reverse
  import targets, legacy `@Bundle` resources, cache restore, and stale-edge
  removal
- Reload-aware fallback routes from Symfony's generated route catalogs under
  `var/cache` or legacy `app/cache`, including modern
  `url_generating_routes.php`, legacy `*UrlGenerator.php` static-property and
  constructor formats, reconstructed placeholder paths, controller defaults,
  canonical aliases, localized route-name normalization, and Assetic-route
  filtering; source declarations remain the preferred navigation target
- Route name completion in PHP (`redirectToRoute`, `generateUrl`) and Twig
  (`seoUrl`, `url`, `path` functions), including path and placeholder details
- Route parameter completion and go-to-definition for placeholders such as
  `{id}` in PHP arrays and quoted, unquoted, or shorthand Twig hashes
- Go-to-definition and hover details for route names
- Find all references for routes
- Diagnostics for missing static route names
- Diagnostics for route names defined in more than one project file
  (`symfony.route.redefined`; the definition Symfony loads last replaces the
  others). Definitions in `vendor/` and test directories are ignored, since
  redefining a bundle route by name is how it is overridden
- Deprecated controller class/method diagnostics on XML/YAML/Twig controller
  references and PHP/Twig route-name usages
- Route completion in Twig anchor `href` and form `action` attributes with
  automatic `path()` insertion and placeholder arguments; concrete static URLs
  support normalized absolute/partial reverse navigation, hover, and
  cross-style references
- JavaScript/TypeScript request URL completion and reverse navigation for
  `fetch()`, Axios, `Request()`, `url`, and Axios `baseURL` contexts
- Contextual import-aware actions for adding `Request` and `UserInterface`
  parameters to public attribute- or annotation-based route actions

### Extension Points

The refactor action "Shopware: How do I change …?" lists every way to change
what a service or route does, and writes the code for the one you pick. It is
offered on route names in PHP and Twig, on service references in XML and YAML,
and on classes and methods in PHP, except in a class of your own. In VS Code,
"Shopware: How Do I Change This?" in the command palette takes any route name,
route path, service ID or class.

The ways come from the source of the installed Shopware, in this order:

- **Extensions** (`Shopware\Core\Framework\Extensions\Extension`): a subscriber
  that runs before the operation, after it or when it fails. The error phase is
  offered when the installed version has it.
- **Events** passed to an event dispatcher: a listener, registered under the
  name the event is dispatched with.
- **Decoration**: a decorator of the abstract class with `getDecorated()`, or of
  the interface of the same vendor. Every method forwards to the decorated
  service. Services that decorate the target already are listed.

For a route or a method, only what that method reaches in its own class counts.
The parents of the class and the decorators its vendor ships are searched as
well; other services it calls are not, look those up by name. Classes marked
`@internal` are left out.

The generated code registers itself through attributes and
`EventSubscriberInterface`, so the plugin has to register the class as a service
with `autowire` and `autoconfigure`.

### Run Order

The refactor action "Shopware: What runs for …, in what order?" shows
everything that runs at one place. It is offered on event names, service tags,
route names, service references, classes and methods, when more than one thing
runs there or a listener of yours does not. In VS Code, "Shopware: What Runs
Here, in What Order?" in the command palette takes an event, a service tag, a
route name, a service ID or a class.

Code lenses above a class and its listener methods tell the place without
opening anything, such as "Runs 4th of 10 in shopware.cart.processor", "Wrapped
by 2 decorators" or "Never runs: No service is registered for the class". A
range such as "Runs 2nd to 4th of 9" means that listeners share a priority and
their order is assumed. A click opens the chain. A class that runs alone has no
lens, and a method that listens to more than three events has one for all of
them. The lenses need a client that supports `shopware.showRunOrder`, and
`features.codeLens` turns them off with all others.

A target can have several chains:

- **Decorators** of a service, outermost first. That is the order of a call.
- **Services with a tag**, when the target is the tag, has it, or iterates over
  it. A decorator stands in the place of the service it decorates.
- **Listeners** of an event. An extension of Shopware has one chain for each
  phase. For a route or service, the events it publishes count.

The order follows the rules of Symfony's container: priorities from tags,
`#[AutoconfigureTag]`, `#[AsTaggedItem]`, `#[AsEventListener]`, `#[AsDecorator]`,
`getDefaultPriority()` and `getSubscribedEvents()`, then the order of
registration. Entries of your own project and extensions are marked. Your own
listeners that never run, for example because the class is no service or has no
`autoconfigure`, are listed with the reason. So is everything of a plugin that is
not active.

The names of tags may be class constants, in PHP and attributes as
`Contract::TAG` and in YAML as `!php/const Contract::TAG`.

The shop keeps the state of its plugins in the database, which the language
server does not read. Shopware also writes it into the container it compiles in
a debug environment such as `dev`, and the run order takes it from there
(`var/cache/<env>/*DebugContainer.xml`, not from the test environment). It is as
current as that file: clear the cache of the shop when it is out of date.
Without such a file every extension counts, and so does a plugin the container
does not know, for example one that was never installed. The answer says which
of these applies.

Some things are not known without a running shop:

- Whether an extension is active, when there is no compiled container.
- The order of equal priorities across files. It is marked as assumed: services
  of Shopware first, then those of plugins, then those of Symfony.
- What code or a compiler pass adds or removes when the container is built, such
  as telemetry listeners that a setting turns off. An installed Shopware with a
  compiled container in `var/cache` helps: services it leaves out are not listed.

### Feature Flag Support
- Feature flag completion in PHP (`Feature::isActive()`), Twig (`feature()`), and SCSS files
- Go-to-definition for feature flags

### System Config Support
- System config key completion in PHP (`SystemConfigService::get()`, `getInt()`, `getString()`, `getFloat()`, `getBool()`, `set()`, `getDomain()`)
- System config key completion in Twig (`config()` function)
- Go-to-definition for system config keys

### Symfony Validator Support
- Inherited constraint-option completion, definition, hover, diagnostics, and
  typo actions for PHP constraint arrays and attributes
- `validators`-domain translation intelligence for constraint properties,
  object/attribute options, and violation builders
- Constraint-to-validator and constraint-message-to-catalog code lenses with
  exact, one-based navigation targets

### Symfony Messenger Support
- Persistent message graphs from class/method `#[AsMessageHandler]`
  attributes, legacy subscribers, and PHP, YAML, or XML
  `messenger.message_handler` service tags
- Typed `MessageBusInterface::dispatch()` site indexing, including messages
  held in variables and union-typed handler parameters
- Cross-language message/handler completion, navigation, Find References,
  hover, diagnostics, typo actions, and message/handler code lenses
- Native CST recognition of legacy
  `MessageSubscriberInterface::getHandledMessages()` return and yield forms
- Persistent cache restore and stale-file removal

### Symfony Environment Support
- Persistent environment declarations from `.env`, `.env.*`, `*.env`,
  Dockerfiles, and Compose `environment` mappings or sequences
- `%env(...)%` variable completion in PHP, YAML, and XML plus direct PHP
  `env('…')` and `#[Autowire(env: '…')]` support, including incomplete
  expressions and chained processors such as `resolve:int:VARIABLE`
- Go-to-definition across every declaration, workspace Find References, and
  hover with declaration sources and processor details
- Secret-like values are redacted from hover output
- Persistent cache restore and stale-file removal

### Doctrine DBAL Support

- Typed DBAL QueryBuilder/Connection table, column, and join-alias completion,
  navigation, and hover backed by Shopware DAL definitions.
- Table and column typo diagnostics and quick fixes use Shopware DAL storage
  names, excluding association-only fields. Unknown tables without a nearby
  indexed match are left alone.
- Custom DBAL types are discovered from literal/class-constant `getName()`
  returns, conventional class names, DoctrineBundle YAML/XML and PHP
  `extension('doctrine', …)` registrations, and static runtime `addType`,
  `overrideType`, and type-registry registrations.
- Type registration classes have subtype-filtered completion, navigation,
  hover, missing/invalid-class diagnostics, typo fixes, and references between
  registration keys and implementation declarations.
- The existing `symfony.doctrine` domain controls DBAL support. ORM/ODM
  mappings, repository inference, DQL, mapping actions/code lenses, and the
  Doctrine entity browser are no longer provided. General PHP intelligence
  remains available for installed library classes.

### Theme Config Support
- SCSS variable completion from theme configuration (prefixed with `$`), plus
  conservative unknown-variable diagnostics backed by workspace declarations
  and SCSS-enabled `theme.json` fields
- Twig `theme_config()` function key completion
- Go-to-definition for theme config fields
- `label` and `helpText` in a `theme.json` are reported
  (`shopware.theme.deprecated-text`), because Shopware 6.8 no longer shows them.
  A quick fix moves all of them into the theme's Administration snippet files
  under the keys the theme manager builds, with the same result as
  `bin/console theme:migrate-translations <theme> --strip`, but without a
  running shop. The formatting of `theme.json` is kept. Themes that support a
  version older than 6.7.1 still need the texts, so nothing is reported there.

### SCSS Variables
- Completion after `$` of the variables a stylesheet can use: those declared in
  the stylesheets of the workspace, Bootstrap's included, and the parameters
  and local variables in scope, each with its value
- Hover shows every declared value of a variable and its file, `theme.json`
  included. A value that only names another variable is followed to the end when
  that is unambiguous.
- A color swatch at every usage of a variable that holds a color, `theme.json`
  fields included, also when it gets the color through other variables. The
  declaration closest to the stylesheet counts: its own, then one in the same
  theme, then those of the project without the themes it does not build on.
  There is no swatch when these disagree or for a parameter. Colors computed
  with Bootstrap's `tint-color()`, `shade-color()` and `shift-color()` or with
  Sass's `rgba()`, `mix()`, `lighten()`, `darken()` and similar functions are
  calculated, unless the project defines a function of that name itself.
  The picker leaves a variable as it is; it edits the color where it is written.
- Go-to-definition from a variable to its declaration, and find-references from
  either of them, in `.scss` files and the style sections of `.vue` files.
- Find-references from a field in `theme.json` to the styles using it
- Sass's scoping applies: a parameter or a variable of a block is not mixed up
  with a global one of the same name. Administration and Storefront styles are
  kept apart, and a `@use` namespace limits a variable to its module.
- All of this works in the interpolations of a string (`"#{$name}"`) too
- Rename of a variable, from its declaration or a usage. A parameter is renamed
  together with the named arguments of its calls (see
  [SCSS Rename](#scss-rename)).
- In a theme, a quick fix on an unknown variable adds it to `theme.json`, and a
  code action on a declaration moves the variable there (see
  [Variables to theme.json](#variables-to-themejson))

### Variables to theme.json
Both actions work in the stylesheets of an extension that has a
`Resources/theme.json`.

- **Shopware: Add $name to theme.json**, a quick fix on a variable nothing
  defines (`scss.variable.unknown`). The type is `color` or `fontFamily` when
  the variable's name or the property using it says so, and otherwise `text`.
  The value is left empty for you to fill in; Sass leaves a property with an
  empty variable out of the CSS.
- **Shopware: Move $name to theme.json**, on a declaration at the top level of a
  stylesheet. The field takes over the value and the declaration is removed,
  because it would overrule the value set in the shop. The type is `color` for
  a color, `number` for a whole number, `fontFamily` for a list of fonts and
  otherwise `text`.

The new field follows the last one of the same type: it gets the same tab,
block and section, the next order, and a label if the theme writes labels. The
formatting of the file is kept, and `config` and `fields` are created when they
are missing.

Shopware writes the fields in front of all styles, so a variable is only moved
when it means the same there. It is not when

- its value reads another variable, calls a function that is not one of CSS, is
  a map, or is `true`, `false` or `null` (Shopware writes a switch as `0` or
  `1`, and Sass takes both for true);
- the theme declares the variable more than once;
- the Storefront or Bootstrap has a variable of that name, unless the
  declaration is in the theme's `overrides.scss`, which comes before them.

### SCSS Imports
- Path completion in `@import`, `@use`, `@forward` and `meta.load-css`, one
  directory at a time, with the aliases described below
- Diagnostics for a path that leads to no file (`scss.import.missing`), unless
  it can belong to a package that is not installed
- Go-to-definition from the path of an `@import`, `@use`, `@forward` or
  `meta.load-css` to the stylesheet, in `.scss` files and the style sections of
  `.vue` files
- Partials, omitted extensions and index files are found as Sass does. `~scss/`
  leads to the Administration's shared styles, other `~` aliases are read from
  the `resolve` entries in the `theme.json` of the extension and the
  Storefront, and packages are found in `node_modules`.

### SCSS Mixins
- Mixin name completion after `@include`, which inserts the required arguments
  as placeholders
- Go-to-definition from an `@include` to its `@mixin`, and find-references
  from either of them, in `.scss` files and the style sections of `.vue` files
- Hover with the parameters, their default values and the comment above the
  definition
- Signature help with the current parameter while the arguments are typed
- Diagnostics for an `@include` that leaves out a required argument
  (`scss.mixin.missing-argument`), passes one the mixin does not take
  (`scss.mixin.invalid-argument`) or names a mixin that does not exist
  (`scss.mixin.unknown`)
- Administration and Storefront styles are kept apart, and a `@use` namespace
  limits an include to its module
- [Rename](#scss-rename) of the mixin and its parameters

### SCSS Functions
- Function name completion in values, which inserts the required arguments as
  placeholders
- Go-to-definition from a call to its `@function`, and find-references from
  either of them, in `.scss` files and the style sections of `.vue` files.
- Hover with the parameters, their default values and the comment above the
  definition
- Signature help with the current parameter while the arguments are typed
- Diagnostics for a call that leaves out a required argument
  (`scss.function.missing-argument`) or passes one the function does not take
  (`scss.function.invalid-argument`). A function that is not defined is not
  reported, because Sass writes its call to the CSS. A function named like one
  of CSS or Sass, such as `scale`, is only checked in the file defining it.
- [Rename](#scss-rename) of the function and its parameters
- All of this works in the interpolations of a string (`"#{name()}"`) too

### SCSS @extend

- Completion after `@extend` of the classes and placeholders (`%name`) a
  stylesheet can use
- Go-to-definition to the rule that styles the class. A class generated in a
  loop leads to its selector, so `.col-12` leads to
  `.col#{$infix}-#{$i}` and `.bg-light` to Bootstrap's utility map.
- Find-references of a class includes the `@extend` rules naming it.
  Placeholders have references too.
- Diagnostics for a class or placeholder no stylesheet declares
  (`scss.extend.missing`), for which Sass stops the build. Add `!optional` when
  it may be missing. A name that some generated class can match is not
  reported: `.btn-primry` fits `.btn-#{$color}`.
- Administration and Storefront styles are kept apart.

### SCSS Semantic Highlighting

Semantic tokens show what the names in `.scss` files and the style sections of
`.vue` files stand for. Names without a token keep the color of the syntax
highlighting.

| Name | Token |
| --- | --- |
| Parameter, and the named argument of a call | `parameter` |
| Local variable, loop variables included | `variable.local` |
| Field of a `theme.json` | `variable.themeConfig` |
| Variable of an installed package, such as Shopware or Bootstrap | `variable.defaultLibrary` |
| Mixin or function a stylesheet defines | `function` |
| Mixin or function of an installed package | `function.defaultLibrary` |

Definitions have the `declaration` modifier too. Your own global variables and
the functions of CSS and Sass, such as `calc()` or `darken()`, have no token.

In VS Code, parameters and local variables are italic, and fields of a
`theme.json` have the color of constants. The standard themes use one color for
all functions. Change any of this in the settings:

```json
"editor.semanticTokenColorCustomizations": {
  "rules": {
    "function:scss": { "bold": true },
    "*.defaultLibrary:scss": "#808080"
  }
}
```

### SCSS Rename

Rename changes a variable, parameter, mixin or function in every stylesheet that
can use it, unsaved changes included. Names interpolated into a string or a
`/* */` comment and those passed to `mixin-exists()`, `get-function()` and
similar functions follow; plain mentions in comments do not. Each changed
stylesheet is read again to make sure that every name in it still means the
same.

A rename is refused, with the reason, when:

- an installed package (below `vendor` or `node_modules`) declares the name, or
  uses it in the Storefront. A theme that sets `$primary` cannot rename it.
- the variable is a field of a `theme.json`: shops save their settings under the
  field's name
- the new name is already used, or a local variable of that name would take over
- a function has the same name as one of CSS or Sass, or is passed by name to
  another one (`map-loop($map, name)`)
- calls name a parameter of a mixin or function that has several definitions
- a `@forward` rule lists the mixin or function

Names that PHP or the `<css>` element of a `config.xml` gives to the theme
compiler, and prefixes added with `@forward … as`, are not followed. Shopware's
own use of a variable is only known when its styles are in the workspace.

### Admin Component Support
- Native `.vue` single-file component support preserves one lossless tree with
  full-file ranges for embedded template, JavaScript/TypeScript, and SCSS
  sections. Administration language features are routed by the active section.
- Component contracts are indexed directly from both Options API definitions
  and `<script setup>` macros, including typed/runtime props, emits, models,
  template-visible bindings, imported local components, slots, and
  extensibility blocks. The same contracts drive markup completion, hover,
  navigation, references, rename, semantic tokens, and diagnostics.
- Type-only `<script setup>` contracts resolve lazily across imported
  interfaces and aliases, including intersections, generics, `Partial`,
  `Required`, `Pick`, `Omit`, `withDefaults`, event maps, and callable emit
  overloads. Prop/event navigation retains the external declaration owner and
  type-file edits do not require reindexing the consuming Vue component.
- Typed `defineSlots` declarations contribute named slots and scoped payload
  members, including imported payload interfaces. Reactive `defineProps`
  destructuring preserves aliases, defaults, exact local declaration ranges,
  and external type ownership. Open Vue documents use a non-mutating live
  contract overlay, so completion, hover, navigation, diagnostics, and semantic
  classification reflect unsaved component edits immediately, including newly
  added type imports, local interfaces, nested object members, and `v-for`
  element contracts without first updating the persistent workspace index.
- Components that pass `$attrs` on to another component (`v-bind="$attrs"` or
  `v-bind="{ ...$attrs }"`) also offer that component's props and events, and
  its slots when the template passes them on by name. `<mt-card>` therefore
  offers `title` from Meteor next to `position-identifier` from Shopware's
  wrapper. Navigation leads to the real declaration. Attributes that Vue passes
  to the root element on its own, and computed copies of `$attrs`, are not
  followed.
- `this.$refs.` and `$refs.` offer the `ref="…"` names of the component's
  template, and `$refs.grid.` the members of the referenced component. A ref
  inside a `v-for` is an array and offers none. `$emit('')` offers the events
  the component declares or emits, and `this.$super('')` the methods and
  computed properties of the overridden or extended component, starting with
  the method the call stands in. Go-to-definition works on all of these names,
  hover on refs, their members and `$super` names.
- Template-local PascalCase or kebab-case component imports resolve directly to
  their indexed `.vue` definition even when they are not globally registered.
  Unsaved imports immediately drive tag/prop/slot completion, navigation,
  hover, semantic tokens, diagnostics, dynamic-component contracts, references,
  and safe slot refactors without leaking the open buffer into SQLite.
- Open Administration buffers form one workspace-scoped live contract overlay.
  A parent component therefore observes unsaved prop, event, slot, and scoped
  payload changes in an imported `.vue` child, while unsaved imported `.ts`
  interfaces are resolved lazily without reparsing that child. Closing either
  buffer removes only its in-memory overlay and falls back to the current
  persisted generation.
- The same overlay composes Shopware's legacy three-file components: live
  `Component.register` loaders replace registrations by source file, live
  Options API `.js`/`.ts` exports replace props, events, and template members,
  and live imported Twig files replace slots and extensibility blocks. Changes
  drive completion, diagnostics, and navigation across open files, and trigger
  a debounced refresh of dependent Administration diagnostics.
- Administration runtime registries use the same source-file replacement
  semantics for unsaved `.js`, `.ts`, and `.vue` buffers. Mixins, modules and
  routes, services, Pinia stores and imported setup factories, directives,
  filters, CMS elements/blocks, and privileges therefore update every provider immediately;
  deleting an entry in an open file hides its stale SQLite value until close.
- Effective component models across register, extend, override, imported
  definitions, and registered mixins
- Component tag and inherited prop completion in administration Twig templates,
  with lossless runtime/TypeScript `PropType` information, requirements,
  defaults, allowed-value completion from Shopware `validValues` and Meteor
  literal unions, plus closed literal domains from runtime validators such as
  `['small', 'large'].includes(value)` and validator-local immutable literal
  arrays, hover, source navigation, and conservative invalid-value diagnostics
  with typo fixes. Imported, mutable, dynamic, or compound validators remain
  open. A closed string validator also supplies the proven string type when a
  legacy component omits the redundant `type: String`.
  Exact `if (!value.length) return true` guards on proven string props retain
  the empty string alongside the subsequent closed literal domain. The same
  value completion and validation applies to direct attributes and literal
  values forwarded through component-level `v-bind="{ ... }"` objects.
  Source-owned prop JSDoc descriptions from Options API declarations and
  local or imported TypeScript `defineProps` contracts are persisted through
  inheritance and shown in both markup completion and hover.
  Every effective prop retains an exact declaration range for navigation and
  hover; legacy `props: ['name']` entries target the string content while
  remaining deliberately non-identifier declarations for rename safety.
- Component events from Options API `emits`, inferred `$emit` calls,
  `defineEmits` signatures, imported TypeScript contracts, `defineModel`, and
  generated Meteor declarations retain exact source ranges and source-owned
  documentation. Legacy Shopware `@event` annotations supply public payload
  contracts when `$emit` uses an imported constant; an explicit `emits`
  declaration remains authoritative over stale annotations. Event completion,
  hover, `$event` typing, model navigation, and reference declarations therefore
  use the documented public contract and land on its exact event token.
- Component slots from Twig/Vue `<slot>` tags, dynamic `:name` families,
  `defineSlots` contracts, imported TypeScript types, and generated Meteor
  declarations retain exact source ranges. Definition and reference requests
  select the literal, type member, implicit default tag, or dynamic name
  expression that owns the effective slot contract. Scoped payload members
  retain their own exact ranges from direct attributes, `v-bind` object keys,
  imported type members, and Meteor payload declarations.
- Source-owned `@deprecated` metadata for Administration components and props,
  including inherited props, is persisted and exposed through struck-through
  completion items, hover and document outlines, plus hint diagnostics on
  static or safely closed dynamic markup contracts
- Source-owned `@deprecated` metadata for Administration Options API and
  setup-return members survives inheritance and marks `this.*` and component
  template completion, hover, live outlines, and diagnostics
- Administration Twig extensibility blocks retain exact source ranges and
  `@deprecated` metadata across component inheritance and overrides. Parent
  block completion, hover, definition navigation, deprecated-use hints, and
  typo diagnostics with replacement actions share the same effective contract.
  Extend/override templates may introduce their own blocks; only a close
  misspelling of a parent block is diagnosed.
  Lexical inputs captured at the parent block declaration, such as data-grid
  `item` and `column` variables, remain typed and navigable inside overriding
  templates and survive persistent-cache restoration
- Native Administration blocks (experimental since Shopware 6.7.16) work beside
  Twig blocks. A `.vue` component declares them with `<sw-block name="…">`, and
  the component an `.override.vue` file overrides comes from its file name. The
  name in `<sw-block extends="…">` is completed from the blocks of that
  component, Twig and native, with hover and definition navigation. A name the
  component does not have is reported, because Shopware silently ignores it;
  nothing is reported while the component, its parent or its blocks are unknown.
  Twig overrides see the native blocks of a `.vue` component as well
- Administration `<sw-block extends="…">` declarations are diagnosed when
  nested or placed under conditional/repeated Vue or Twig control flow;
  conditional and repeated `<sw-block-parent>` rendering is rejected as well
- Vue `<component is>`, `:is`, and `v-bind:is` selectors are component-aware:
  static literal candidates participate in completion, hover, navigation,
  semantic highlighting, references, rename, and missing-component fixes.
  Complete ternary selectors expose the intersection of safe prop/event/model
  completions while hover, navigation, and diagnostics retain every possible
  component contract. Closed literal unions returned by the owning component's
  computed values or methods are resolved through the effective inherited and
  mixed-in member model as well; open props, services, mutable state, and
  unresolved return branches remain conservative. Vue Router's scoped
  `Component` value is joined with the indexed Administration module route
  tree, so direct child-route views expose the same finite dynamic contracts,
  including destructured aliases and whole-slot-object access
- Component props are source-owned symbols across Options API declarations,
  runtime and typed `defineProps`, imported TypeScript contracts, generated
  Meteor declarations, `this.prop` JavaScript access, inherited consumers, and
  Twig attributes. Their exact declaration ranges survive the persistent index,
  so markup navigation selects the prop token rather than only its source line;
  Find References and conflict-checked rename preserve camelCase declarations
  and kebab-case markup
- Statically named fields in component-level object bindings such as
  `v-bind="{ title, disabled: isDisabled }"` use the same prop contracts for
  completion, typed hover and diagnostics, navigation, semantic highlighting,
  Find References, and rename. Shorthand renames expand to explicit key/value
  pairs so public props and private component members retain separate identities;
  computed keys and runtime spreads remain conservative
- Default and named `v-model` directives are modeled as compound prop/update-
  event contracts, including legacy Options API `model` declarations and
  Meteor `defineModel` declarations. They participate in completion, typed
  hover, navigation to both contract sides, semantic highlighting, Find
  References, required-prop checks, writable-expression validation, and
  conservative value-type diagnostics. Compound model renames remain
  read-only until both declaration identities can be rewritten atomically.
  A named model is also recognized as supplying its argument prop when legacy
  components omit the matching update event from their indexed metadata, while
  event/type features remain conservative until the complete pair is known
- Template-scoped Options API `components` aliases participate in tag/prop/slot
  completion, hover, navigation, semantic highlighting, references, safe
  rename, and diagnostics without leaking into the global component registry.
  Static Vue application component maps registered through Shopware's
  kebab-case adapter are indexed as globals, including compound Meteor exports
- Catalog-backed unknown `sw-*` / `mt-*` tag diagnostics stay conservative for
  plugin custom elements and offer a paired opening/closing-tag typo fix
- Semantic highlighting for registered component tags, props, events, and
  named slots in Administration Twig templates
- Meteor `mt-*` component props, typed events, and typed scoped-slot payloads
  from the installed `@shopware-ag/meteor-component-library` TypeScript
  declarations. Runtime-compatible `mt-link` route-location objects and numeric
  `mt-icon` sizes augment the narrower generated declarations used by Meteor
- Source-aware component events from `emits`, static `$emit` calls, and Meteor
  listener declarations, with canonical `@event-name` completion, typed hover,
  navigation to the declaration, and source-owned Find References across
  inherited component listeners; conflict-checked rename preserves camelCase
  JavaScript declarations and kebab-case Twig listeners
- Entity fields complete behind a component member in Administration Twig
  (`product.manufacturer.name`) and JavaScript (`this.product.manufacturer.name`),
  with their type on hover and navigation to the PHP definition. They come from
  the generated `EntitySchema` types when the project has them, otherwise from
  the PHP entity definitions, including `translated`, collections and the fields
  other extensions add under `extensions`. The type of the member has to be
  known, for example from a repository created with a name (`create('product')`)
  or from an association (`create(this.product.media.entity)`)
- The same works for values of every registered Pinia store, your own included:
  `Shopware.Store.get('swOrderDetail').order.`, members taken with `mapState`
  and `mapActions`, and `this` and `state` inside the store itself. Undeclared
  state has the type of the typed parameter an action writes to it, and an
  undeclared getter the type of the state it returns. The store name can be a
  constant, and the options can come from another file
- `const` variables, destructured ones and typed parameters keep the type of
  their value: `const { product } = Store.get('swProductDetail')` or
  `const order = await this.orderRepository.get(id)`. Variables declared with
  `let`, parameters without a type and callback parameters are not followed
- The code in the `${…}` of a JavaScript template string is code like any other:
  `${this.product.name}` completes, explains itself on hover, leads to its
  definition, and counts as a use in Find References, rename and inspections
- A prop declared only as `Object` or `Array` has the type of what the parent
  templates pass (`<sw-order-user-card :order="order">`), followed up to three
  parents up and through `v-for`. The parents have to agree, and at least half
  of the values have to be known; otherwise the prop stays untyped. The
  parent of a routed component is the one whose `<router-view>` renders it.
  Values passed by a slot prop or only in JavaScript are not followed, and open
  parent templates count as last saved. Members of such a prop are never
  reported as unknown
- The slot prop `item` of a list component (`sw-data-grid`, `sw-entity-listing`,
  `sw-entity-single-select`, your own) has the type of what the template passes
  to it: the entries of `data-source`, `items`, `collection`, `entity-collection`
  or `options`, else the entity of `repository` or `entity`
- `{{ }}` in an Administration template belongs to Vue and offers only names of
  the component and JavaScript. Functions, filters, tags, variables and
  templates that PHP registers for the Storefront are left out, because Twig.js
  renders these files. Product export templates such as `body.xml.twig` keep
  them. Strings such as snippet keys offer no component members
- Vue's own directives (`v-if`, `v-else`, `v-for`, `v-show`, …) complete in
  Administration Twig and explain themselves on hover. Directives that cannot
  apply are left out: a second condition on one element, `v-model` on a plain
  element that is no form field, and `v-slot` outside `<template>` and
  components. `v-for` adds a `:key` unless the element has one
- Custom Vue directives registered through `Shopware.Directive.register()` or
  `Directive.register()` are indexed across JavaScript/TypeScript and
  Administration Twig. Options API `directives: { name: ... }` declarations
  are indexed separately, resolve only in their owning component template, and
  correctly shadow an equally named global directive. `Directive.getByName()`
  and `v-name` markup share
  completion, hover, navigation, semantic highlighting, Find References, and
  conflict-checked rename; directive arguments and modifiers are preserved.
  Missing-directive diagnostics are deliberately limited to close typos of an
  indexed name and provide a replacement action, so third-party directives
  installed outside Shopware's registry remain conservative
- Administration filters registered through `Shopware.Filter.register()` or
  destructured `Filter.register()` are indexed with their TypeScript callable
  signatures. Static `Filter.getByName()` calls support completion, typed
  hover, navigation, Find References, conflict-checked rename, workspace
  symbols, and conservative missing-filter diagnostics with typo fixes. Open
  JavaScript, TypeScript, and Vue buffers replace persisted filter definitions
  by source file until the document closes
- Slot name completion in `<template #slot-name>` syntax, hover, and navigation
  to the owning template or declaration, including inherited slots and
  source-owned Find References and conflict-checked rename. Named slots below
  closed dynamic `<component :is>` owners resolve every candidate contract:
  completion and semantic highlighting use their safe intersection, hover,
  navigation, and references retain matching declarations, and rename proceeds
  only when all matches share one source identity; runtime-open owners remain
  conservative. Scoped payloads below those dynamic owners use the same policy:
  common fields complete and highlight safely, differing field types surface as
  unions or callable overloads, definitions/references retain every candidate
  declaration, and destructured aliases support shadow-aware lexical rename.
  Native `<slot
  :value>` and Meteor payload members provide destructuring completion, typed
  lexical locals, hover, and contract navigation in Twig interpolation and Vue
  directive expressions. Safely resolvable dynamic families such as
  ``column-${property}`` provide the same contract support to concrete
  `#column-name` consumers, while arbitrary runtime forwarding remains
  conservative. Whole-object bindings such as `#content="props"` expose
  contract-backed `props.member` completion, typed hover, declaration and
  reference navigation, semantic highlighting, and typo diagnostics when the
  payload is provably complete. Nested scoped slots retain every visible outer
  binding while preserving normal innermost-shadowing semantics
- Parent component name completion in `Component.extend()` calls, plus
  component registry completion, hover, and navigation for
  `getComponentRegistry().get(...)` and `.has(...)`
- Go-to-definition for component tags, props, events, slots, and parent components
- Hover showing full component details (props, events, methods, computed properties, slots)
- Template and JavaScript `this.*` scope for props, data, computed values,
  methods, injected services, inherited members, and Vue instance built-ins;
  statically returned Composition API `setup()` bindings participate in the
  same model, including aliased returns, unwrapped `ref`/`computed` types, and
  callable completion. Non-returned setup locals remain private. Public
  data/computed/method/setup-return names retain exact source identity through
  inheritance and participate in cross-file Find References and rename from
  either JavaScript or markup; setup/data shorthand returns are expanded to an
  alias during rename so private local bindings keep their original name.
  Signature help exposes parameter names, optional/rest markers, nested
  TypeScript types, and return types for component methods, typed markup member
  calls, Vue instance builtins, and Pinia actions in JavaScript/TypeScript and
  Administration Twig expressions. Range-aware parameter-name inlay hints
  reuse those exact contracts at call sites, suppress same-named arguments and
  ambiguous overloads, and remain conservative for unresolved/dynamic calls.
  Administration Twig interpolation and Vue directive expressions share the
  same template-member completion, hover, and navigation, including Vue
  instance built-ins and safe JavaScript template globals. Close root-member
  misspellings produce conservative diagnostics and replacement actions while
  runtime-spread component scopes remain open. Lexical `v-for`
  aliases support nested shadowing, completion, hover, definition, document
  references, safe rename, and semantic highlighting. Their properties are
  resolved through indexed TypeScript interfaces and type aliases, including
  imports, inheritance, generics, nullable unions, inline object types, nested
  member chains, and nested-loop element propagation. Complete type shapes
  keep generic container members distinct from their element members, so an
  `Array<{...}>` exposes `length`/`map` while indexed and loop values expose the
  object fields. Closed type shapes
  enable conservative unknown-property diagnostics and typo fixes; unresolved
  shapes fall back to document-local observations without false positives.
  Component-root chains use the same resolver, including generated Shopware
  `Entity<'name'>` schemas, extension interface augmentation, and
  `EntityCollection<'name'>` loop element types. Statically named calls with
  declared signatures propagate their return types through optional and nested
  chains, while computed or dynamically named access remains conservative.
  Data/computed values and method signatures retain declared or safely inferred
  types. Legacy JavaScript return expressions are retained until the effective
  component is assembled, allowing inherited computed chains,
  `repositoryFactory.create('entity')`, repository results, and typed
  `Shopware.Store.get(...)` members to resolve through generated entity schemas
  without requiring handwritten TypeScript annotations. Direct instance writes
  also refine weak `null`/`[]` data seeds after mixins, inheritance, and
  overrides are composed, so repository-loaded collections provide typed
  `v-for` bindings. Immutable function-local `const` results are propagated
  through lexically scoped instance writes, covering the common
  `const result = await repository.search(); this.items = result` form.
  Comma- and semicolon-separated TypeScript object fields are equivalent;
  branch-specific union properties remain available as optional values.
  Runtime-inferred object literals stay open for diagnostics while retaining
  their known members for completion and navigation. Component-local element
  writes such as `this.rows.forEach(row => row.selected = true)` augment that
  collection precisely without weakening Shopware entity contracts globally.
  First-parameter values from statically named Promise `.then(...)` arrow
  callbacks are propagated from the awaited receiver as well, while error
  callbacks and dynamic/unbound functions remain conservative.
  `EntityCollection` also exposes its inherited typed Array surface, and safe
  call chains such as `items.filter(...)` or `items.slice(...)` preserve their
  entity element type in computed values and direct `v-for` expressions.
  Statically bound `map` callbacks propagate primitive, nested-member, and
  object-projection result types through optional/nullish collection chains;
  dynamic or branch-dependent callbacks remain conservatively unknown.
  Static array/object literals, typed array/tuple/`Record` index access, and
  `Object.keys`/`values`/`entries`/`fromEntries` retain their key and value
  types when used by computed properties or directly in component markup.
  Markup member chains continue through numeric literals, typed `v-for`
  indices and arithmetic indices, or dynamic `Record` keys, so expressions
  such as `items[index].name` participate in completion, hover, navigation,
  references, and typo diagnostics without treating arbitrary objects as maps.
  Vue object and `Record<K, V>` loops distinguish value, key, and numeric-index
  bindings, while typed `$slots`, `$attrs`, `$refs`, translation helpers, and
  other core instance globals flow through legacy computed/method chains.
  Event handlers expose
  `$event` with native or indexed component payload types
- Indexed Administration services with completion, hover, and navigation from
  `Shopware.Service(...)`, component `inject`, middleware, and decorators;
  imported service factories navigate directly to their implementation
- `Application.getContainer(...)` and `Shopware.Application.getContainer(...)`
  expose all five Bottle.js containers with name completion and members resolved
  from the indexed `FactoryContainer`, `ServiceContainer`, `InitContainer`,
  `InitPreContainer`, and `InitPostContainer` TypeScript contracts. Ambient
  `ServiceContainer` declarations from core, modules, and plugins are merged;
  lexically scoped `const` aliases retain typed member completion, hover, and
  exact definition navigation. Service-container members also participate in
  Find References and safe service rename. Closed factory/initializer contracts
  report only close misspellings and provide replacement actions, while the
  runtime-extensible service container remains diagnostic-open.
- `Shopware.Context` is resolved from the indexed `ContextState` TypeScript
  contract rather than a hardcoded catalog. Nested `app`, `api`, and
  `app.config` fields provide typed completion, hover, exact definition
  navigation, computed-property inference for component markup, and safe typo
  replacements. Inline object-type members retain their recursive structure
  and exact source ranges in the persistent type index; the Context root stays
  diagnostic-open because `useContext()` also exposes runtime helpers.
- `Shopware.Utils` is resolved from the Administration's indexed
  `util.service` default export and its imported utility modules rather than a
  duplicated catalog. Root and nested utility members provide typed completion,
  hover, exact export navigation, signature help, component-expression
  inference, and conservative typo fixes. Lexically visible `const` aliases,
  destructured bindings, and renamed destructuring retain the same contracts
  across nested component methods; mutable or shadowed bindings remain
  unresolved. `Shopware.Utils.EventBus.on`, `off`, and `emit` provide known
  event-name completion, typed payload hover, exact declaration navigation,
  cached references, safe declaration-and-usage rename, and event-specific
  signature help, including lexical EventBus aliases. Known events receive conservative missing-payload,
  payload-type, and handler diagnostics when the mismatch is statically
  provable. External utility functions and the open EventBus event map do not
  produce unsafe missing-member or unknown-event diagnostics, and open event
  names are not offered as rename-safe symbols.
- Indexed Pinia stores with completion, hover, and navigation for
  `Shopware.Store.get(...)` and `Shopware.Store.unregister(...)`, including
  references and safe registry rename plus inline and imported setup-store state,
  getter, and action members; TypeScript state return types, ref/computed
  generics, getter results, and action signatures are preserved for markup
  inference and displayed by completion and hover
- Shopware DAL entity completion, PHP-definition navigation, and entity hover
  in Administration repository creation and static
  `Shopware.EntityDefinition.get()` / `.has()` calls, including embedded Vue
  scripts. Technical entity and field names participate in workspace symbol
  search. Close entity-name misspellings receive conservative diagnostics and
  replacement actions while runtime custom entities and existence guards stay
  unvalidated. Criteria fields and associations retain completion,
  segment-aware navigation, and owning-entity/type hover across filters,
  sorting, aggregations, field lists, and association paths. Where the file
  shows which repository a Criteria is searched on, they resolve against that
  entity and follow the path association by association, including
  `getAssociation('…')` sub-criteria, attribute entities and the associations
  entity extensions add. A Criteria taken over from the component a file
  overrides or extends (`this.$super('…')`) resolves through that component;
  without a known repository, an explicit entity prefix or an unambiguous
  association target can still narrow the path. When both the repository and
  the prefix are unknown, lookup falls back to fields across entities. For
  a known but invalid path, only completion offers that fallback.
  As in PHP filters and Twig app scripts, field
  paths reflect unsaved edits to PHP definitions and entity extensions.
- In JavaScript, TypeScript and Vue scripts, pass each field as a separate
  argument to `addFields`. Call `addAssociation` once for each association
  path. For example, completion offers only product associations in
  `addAssociation` and manufacturer fields after `manufacturer.` in `addFields`.

  ```js
  const criteria = new Criteria()
      .addAssociation('manufacturer')
      .addFields('id', 'manufacturer.name');

  return this.repositoryFactory.create('product').search(criteria);
  ```

  The same lookup works for fluent calls inside a repository call or a
  component method returning the Criteria. Both `getAssociation('manufacturer')`
  and `getAssociationCriteria('manufacturer')?.addFields('name')` select
  the manufacturer as the owner of subsequent fields.
- `Criteria.equals` and `Criteria.equalsAny` offer values for the resolved
  field in JavaScript, TypeScript and Vue scripts. For example, in
  `Criteria.equalsAny('visibility', [])` on product visibility, completion
  inserts a number such as `10` inside the list. Existing quotes are preserved.
- In JavaScript, TypeScript and Vue scripts, `shopware.dal.unknown-field`
  checks filters, sorting, aggregations, field lists and associations when
  a repository receives the Criteria in the same file. It checks the first
  argument of `search`, `searchIds` and `aggregate`, and the third argument
  of `get`. If several definitions share an entity name, a known association
  can still identify the owner of a nested field. The rule suggests a
  replacement only when one spelling stands out. Disable the rule with
  `diagnostics.rules.shopware.dal.unknown-field` set to `off`.
  Twig app scripts retain their separate `app_script.unknown-field` setting.
- Indexed Administration modules with completion, hover, navigation, cached
  references, and conservative missing-module diagnostics for
  `getModuleRegistry().get(...)`/`.has(...)`; module configuration objects may
  be inline or lexically bound to a `const`. Indexed routes include nested
  routes, local child-route factories, and statically named routes appended by
  inline or referenced `routeMiddleware` functions, with completion, hover,
  navigation, cached references, missing-route diagnostics, and typo fixes from JavaScript redirects,
  navigation/settings metadata, Vue Router `push`/`replace`/`resolve` locations,
  and Twig `:to`/`:route`/`:router-link` bindings
- Indexed Administration ACL role keys and concrete permissions, plus the
  source-less built-in `admin` administrator privilege, with
  completion, hover, and navigation in `acl.can(...)`, privilege-service calls,
  route/menu `privilege` fields, and dependency arrays; Vue expressions inside
  Administration Twig attributes participate in the same completion,
  navigation, hover, cached-reference, and missing-privilege typo-fix flow
- Indexed Shopware CMS element and block registrations, including labels,
  categories, render/configuration/preview components, and block-slot element
  references. Registration names support completion, hover, navigation,
  references, workspace symbols, safe rename, missing-name diagnostics, and
  typo fixes. The component/configuration/preview component links themselves
  support component completion, hover, navigation, references, safe rename,
  missing-component diagnostics, and typo fixes. CMS registry provenance is
  retained through computed values so
  dynamic markup such as `elementConfig.component` and
  `cmsElements[element.type].configComponent` exposes the concrete indexed
  component prop contracts.
- Workspace symbol search for Administration components and their public
  props, events, models, and slots (including markup-form queries such as
  `help-text`, `@save`, and `#actions`), plus mixins, global and component-local
  custom Vue directives, filters, modules and routes, CMS elements and blocks, services,
  Pinia stores and members, and ACL roles and permissions
- Bidirectional component code lenses link JavaScript/TypeScript registrations
  and imported definitions to their Twig templates and extensions, and link an
  Administration component template back to its owning definition and
  extension registrations
- Live document outlines and breadcrumbs for Administration component
  registrations/definitions, including props, events, injected services, data,
  computed values, methods, local components/directives, Twig blocks, slots,
  and scoped-slot payload fields; unsaved edits are reflected from the open CST
- Same-document semantic occurrence highlights for Administration components,
  props, events, models, slots, instance members, scoped-slot and `v-for`
  bindings, services, stores, routes, ACL keys, and other indexed registry
  identities; cached occurrences from the open file are replaced by the live
  unsaved CST before highlighting or Find References results are returned
- Linked editing for paired Administration component tags keeps opening and
  closing names synchronized from the live Twig CST, including nested custom
  components and Vue's dynamic `<component>` element; native HTML tags and
  incomplete/self-closing pairs are left untouched
- Live folding ranges for Administration JavaScript/TypeScript import groups,
  configuration objects, arrays, method bodies, and block comments, plus Twig
  blocks, comments, component markup bodies, and multiline self-closing tags;
  line-based ranges come directly from the open CST and retain no index state
- Smart selection expansion for Administration JavaScript/TypeScript and Twig
  starts at the exact token and walks strict native-CST parents through member
  expressions, methods, option objects, Vue bindings, attributes, tags,
  component bodies, Twig blocks, and the complete live document; multi-cursor
  requests preserve input order and UTF-16 coordinates
- Cross-language call hierarchy for source-owned Administration component
  methods and Pinia actions. Incoming callers are grouped by component method,
  store action, or Twig template; outgoing calls are verified from the native
  JavaScript/TypeScript or Twig CST, with open unsaved documents taking
  precedence over the persisted usage index
- Cached cross-file references for component and module registry names, Twig
  tags, source-owned component instance members, component events and slots
  (including inherited consumers), component model prop/update-event pairs,
  services (including injected `this.*` members), stores and members, mixins,
  ACL privileges, module routes, CMS elements, and CMS blocks
- Conflict-checked cross-language rename for local component names, component
  instance members, events and slots, services, stores, and mixins; generated
  ACL/module identities, ambiguous runtime/mixin members, and external Meteor
  components remain read-only
- Diagnostics for missing required props, statically unbound non-string props,
  provably incompatible typed `:prop` and `v-model` bindings, non-writable
  model expressions, close misspellings of indexed component props, events,
  named models, and slots (including object `v-bind` keys and dynamic slot
  families), plus unknown complete scoped-slot payload fields in both
  `props.member` and destructured `{ member: local }` forms, with
  prefix/modifier-preserving typo fixes,
  unknown component instance members, close misspellings on closed
  `Application.getContainer(...)` contracts, nested `Shopware.Context` fields,
  and closed `Shopware.Utils` utility objects, invalid block
  references, unknown
  Administration Twig privileges, unknown registry `get(...)` targets, and
  unknown module routes with suggested replacements
- Diagnostics for non-existent parent components
- Diagnostics and suggested replacements for unknown Shopware CMS element and
  block names in registry lookups and block-slot declarations
- Code action to add missing required props with type-appropriate defaults

### Administration API Services

The refactor action "Generate Administration API service" on the class of a
PHP controller writes a typed TypeScript service for its Admin API actions:
the routes of the `api` scope below `/api/`. The service is created in the
Administration of the bundle that owns the controller (in the directory the
bundle already keeps services in, else `src/service`), registers itself with
`Shopware.Application.addServiceProvider`, declares itself on the
`ServiceContainer` type and is imported from `main.ts` or `main.js`. For a
controller of Shopware itself the service goes to
`src/core/service/api` of the Administration.

When the controller has a service already, the action reads "Add N missing
actions to Administration API service", and the head of each action that the
service does not request offers "Add … to Administration API service". Both
add methods to the end of the service class and the types they need above
it; what the file holds is never replaced. The service is the file the
generator would write (or the `.js` file of that name), or else the
TypeScript or JavaScript `*.service.*` file of that Administration that
requests the most routes of the controller, TypeScript first. A JavaScript service gets the
same methods without types.

The actions need a client that runs `shopware.generateAdminApiService`;
other clients call `shopware/admin/api-service/generate` (see
[custom commands](custom-commands.md)), and agents the MCP tool
`shopware_admin_api_service`.

Each action becomes one method. Its types come from the controller alone:

| Source in PHP | Generated type |
|---|---|
| Path placeholders | One `string` parameter each |
| `#[MapRequestPayload]`, `#[MapQueryString]` class | Its constructor parameters and public properties, named after the class |
| `$request->request->get('key')`, `$data->getInt('key')` and other reads of a `Request`, `RequestDataBag` or `QueryDataBag` | One key each, typed by the getter or a cast. Required unless read with a default, tested with `has()` or read as a boolean |
| A request or bag passed on to another call, a key that is not a literal, a `Criteria` parameter | An open object: `Record<string, unknown>` or an index signature |
| `new JsonResponse($data)`, `$this->json($data)` | The inferred type of `$data`: array shapes, lists, structs, backed enums |
| An empty `Response`, `JsonResponse(null)` | `void` |
| `BinaryFileResponse`, `StreamedResponse` | `Blob`, requested with `responseType: 'blob'` |
| A response with a status of 400 or above | Left out: the request is rejected |
| Anything else | `unknown` |

A payload or query mapped with a resolver of its own
(`#[MapRequestPayload(resolver: …)]`) is an open object: the request need not
look like the class.

The same reading of the controller checks the requests the Administration
sends (inspection `shopware.admin.api_contract`). For
`this.httpClient.post('/_action/…', payload, { params })` whose route one
controller method answers:

| Code | Reported |
|---|---|
| `admin.api.request-unknown-key` | A key of the payload or of `params` the controller does not read |
| `admin.api.request-missing-key` | A key the controller reads without a default that a request with known keys leaves out |
| `admin.api.response-type` | A member of the declared `Promise<Name>` type the controller does not answer, or answers as another of `string`, `number`, `boolean` |

The keys of a request are known for an object literal, a constant that holds
one and a parameter typed with a `type` or `interface` of the same file. A
controller that takes any key (see the open object above) is not checked.
Quick fixes remove a member from a declared type, add a key the controller
reads to the declared type of the request and correct a primitive type. The controller is read as saved on disk.

Reads made in a service the request is handed to are not followed. A method
whose name `ApiService` uses already gets the HTTP method appended
(`deletePost`).

### Diagnostics

| Diagnostic | Severity | File Types |
|---|---|---|
| Missing snippet keys | Error | Twig, JS/TS |
| Labels and help texts in theme.json | Warning | JSON |
| Missing Symfony route | Error | PHP, Twig |
| Missing icons in `sw_icon` | Error | Twig |
| Missing required component props | Warning | Twig (admin) |
| Misspelled component props, events, models, or slots | Warning | Twig (admin) |
| Incompatible typed component prop binding | Warning | Twig (admin) |
| Invalid static component prop value | Warning | Twig (admin) |
| Missing custom Administration Vue directive typo | Warning | Twig, JS/TS (admin) |
| Missing Administration filter registration | Warning | JS/TS (admin) |
| Misspelled Application container member | Warning | JS/TS/Vue (admin) |
| Misspelled Shopware DAL entity name | Warning | JS/TS/Vue (admin) |
| Unknown Shopware DAL field or association | Warning | PHP, JS/TS/Vue (admin) |
| Missing Shopware CMS element or block registration | Warning | JS/TS (admin) |
| Non-writable component model binding | Warning | Twig (admin) |
| Incompatible typed component model binding | Warning | Twig (admin) |
| Invalid block references in component overrides | Error | Twig (admin) |
| Nested or runtime-controlled Administration block override | Error | Twig, Vue (admin) |
| Non-existent parent component | Error | JS/TS (admin) |
| Outdated block version hash | Warning | Twig |
| Missing block version comment | Warning | Twig |
| Redundant Twig block override | Hint | Twig |
| Undefined PHP classes, variables, and members | Warning | PHP |
| PHP argument, constructor, and return mismatch | Error | PHP |
| Invalid PHP visibility or override | Error | PHP |
| Missing abstract/interface implementation | Error | PHP |
| Missing Messenger subscriber handler method | Warning | PHP |
| Missing Messenger message or configured handler method | Warning | PHP, XML, YAML |
| Invokable Symfony command should declare `int` | Hint | PHP |
| Invokable Symfony command returns a non-integer exit code | Warning | PHP |
| Deprecated Symfony service or service class | Hint | PHP, XML, YAML |
| Service class violates a conventional tag contract | Warning | XML, YAML |
| Missing Symfony container constant or enum | Error | XML, YAML |
| Unknown YAML service named argument | Warning | YAML |
| Missing configured service or event-listener method | Warning | PHP, XML, YAML |
| Incompatible service supplied to a constructor/method argument | Warning | XML, YAML, PHP |
| Deprecated controller action | Hint | PHP, Twig, XML, YAML |
| Deprecated Twig function, filter, custom tag, or typed PHP member | Hint | Twig |
| PHP method call from Twig with missing or incompatible arguments | Warning | Twig |
| Missing or non-enum class in `enum()` / `enum_cases()` | Warning | Twig |
| Invalid `_self` macro import inside a Twig component | Error | Twig |

In PHP files, every diagnostic honors PHPStan and PhpStorm suppression
comments. `@phpstan-ignore <code>`, `@phpstan-ignore-line` and
`@phpstan-ignore-next-line` accept Shopware LSP codes such as
`shopware.php.superglobal` or `symfony.service.missing`; the forms without a
code suppress every diagnostic on the targeted line. `@noinspection` accepts
codes and the matching PhpStorm inspection names for core PHP diagnostics.

Twig, YAML, XML, JavaScript/TypeScript and SCSS files honor `@noinspection`
in their comments (`{# @noinspection twig.macro.missing #}`,
`# @noinspection symfony.service.missing`, `<!-- @noinspection … -->`,
`// @noinspection …`). A comment sharing a line with code suppresses that
line; a comment on its own line suppresses the next line with code. Several
codes may be listed, separated by spaces or commas; without a code, `*` or
`all`, every diagnostic on the line is suppressed.

When a file has several problems of one code with the same quick fix, the
quick-fix menu also offers *Fix all N '<code>' problems in this file*. It
applies the fix to one problem after another, re-checking the file between
steps, and returns one edit, so fixes that share changes (such as an import
several occurrences need) combine correctly.

[`inspections.md`](inspections.md) lists every inspection with its
description, languages, domain and diagnostic codes, generated from the
server.

Clients supporting workspace diagnostics (VS Code's problems panel) also
show problems that rules about the whole project, such as
`symfony.route.redefined`, find in files that are not open. Diagnostics of a
document do not wait for slow inspections: the results of the fast ones are
published first. An inspection taking longer than 200 ms is logged once as a
warning; `SHOPWARE_LSP_TRACE_DIAGNOSTICS=1` logs every inspection's time.

The former `shopware.admin` inspection is split into
`shopware.admin.component`, `shopware.admin.component_api`,
`shopware.admin.member`, `shopware.admin.module`,
`shopware.admin.block_override` and `shopware.admin.migration`, and
`shopware.migration` into `shopware.migration.api`,
`shopware.migration.signature` and `shopware.migration.behavior`. Diagnostic
codes are unchanged; `diagnostics.inspections` entries naming the old IDs fail
validation and must use the new ones.

Store metadata diagnostics (composer.json, app manifest, theme.json, extension
icon, and the files an app may ship) require
`validation.store_compliance: true` in the extension's config. Like
shopware-cli, the server prefers `.config/shopware-extension.yml`, then
`.shopware-extension.yml`, then `.shopware-extension.yaml`, relative to the
plugin root. The first existing file is selected without merging. Missing or
false settings leave these diagnostics disabled; unsaved edits take effect
immediately.

### Commands
- `shopware/forceReindex` - Trigger a full re-index of the workspace
- `shopware/cache/list` - List the workspace caches of this machine
- `shopware/cache/clear` - Delete the stale or all caches of other projects

## Supported File Types

| File Type | Features |
|---|---|
| PHP (.php) | Completion, hover, go-to-definition, references, signature help, rename, diagnostics, code actions, code lens |
| Twig (.twig) | Completion, go-to-definition, hover, diagnostics, code actions, code lens |
| XML (.xml) | Completion, go-to-definition, diagnostics, code actions |
| YAML (.yaml, .yml) | Completion, go-to-definition, diagnostics, code actions |
| JSON (.json) | Indexed for snippets and theme config |
| JavaScript (.js) | Completion, go-to-definition, hover, diagnostics (admin) |
| TypeScript (.ts) | Completion, go-to-definition, hover, diagnostics (admin) |
| Vue SFC (.vue) | Administration component indexing and template/script/style language features |
| SCSS (.scss) | Completion, hover, signature help, go-to-definition, semantic highlighting, variable, mixin and function references and rename, `@extend` navigation, unknown-variable, missing-import, missing-class, mixin and function diagnostics, color swatches and color picker |
| Dotenv (.env, .env.*, *.env) | Go-to-definition, references, hover |
| Dockerfile / Compose | Environment declaration navigation, references, hover |

## Development

### Architecture

The executable is a small composition root. The LSP `initialize` request
selects the workspace; only then does `swlsp-app` (`crates/app`) construct the scanner,
shared index store, domain indexes, and feature providers. One server process
supports one workspace root. Multi-root clients should start one process per
workspace.

Language parsing is registered centrally in `swlsp-language`. PHP,
Twig/HTML, XML, YAML, JSON, JavaScript/TypeScript, SCSS, Vue, and embedded
XPath use the native lossless CST frontends in the `crates/parser-*` crates,
built on the shared `swlsp-syntax` tree; protocol DTOs do not contain
parser-specific state. A file is parsed once and the immutable syntax context is shared across
indexers and LSP providers.

Workspace index data lives in one namespaced SQLite store. File replacement,
deletion, and force-clear operations are transactional across repositories;
file fingerprints are committed only after all indexers succeed. Filesystem
changes have one source of truth: the scanner's watcher, built on the `notify`
crate (inotify on Linux, `ReadDirectoryChangesW` on Windows, and native
FSEvents on macOS, which avoids kqueue's one-descriptor-per-file cost on large
Shopware workspaces). All workspace resources are closed by the
application lifecycle.

The contributor-facing architecture documentation is indexed in
[`docs/README.md`](README.md). Start with the
[system architecture overview](architecture.md), then the subsystem you need:
[parser, CST, and queries](parser-architecture.md),
[indexing and persistence](indexing.md),
[LSP server and providers](lsp-server.md),
[diagnostics and quick fixes](diagnostics-pipeline.md), or the
[refactoring engine](refactoring-engine.md).
The PHP semantic pipeline and its extension contracts are documented in
[`php-semantic-engine.md`](php-semantic-engine.md).
The staged feature mapping from the PhpStorm Symfony plugin to LSP capabilities
is tracked in [`symfony-plugin-roadmap.md`](symfony-plugin-roadmap.md).

### Requirements

- Rust via rustup; `rust-toolchain.toml` pins the toolchain (1.98.0, with
  clippy and rustfmt) and rustup installs it on first use
- A C compiler (SQLite is compiled into the binary through `rusqlite`)
- [mise](https://mise.jdx.dev/) for the local tasks, Node.js and Python

Run `mise install` at the repository root, then `mise tasks` to list the
commands in `mise.toml`.

```bash
mise run build        # target/release/shopware-lsp
mise run rust-check   # cargo fmt --check, clippy -D warnings, cargo test,
                      # and compilation of the real-world integration suite
mise run check        # Rust, VS Code and Zed validation
```

Release binaries are compiled natively per target in CI
(`.github/workflows/build-binaries.yml`) for macOS, Linux (a glibc build and
a static musl build for Alpine), and Windows, then packaged by GoReleaser
(`.goreleaser.yaml`: archives and `deb`/`rpm`/`apk` packages) and
`scripts/build-vsix-release.mjs`. `mise run release` builds the host binary and
packages the host VSIX and `SHA256SUMS` into `out/`. Add `--pre-release`
to mark the VSIX as a pre-release.

```bash
mise run release -- --pre-release
```

See [RELEASING.md](../RELEASING.md) for the full pipeline.

The VSCode Marketplace and Open VSX only accept numeric `major.minor.patch`
extension versions; semver pre-release identifiers such as `0.3.0-rc.1` are
rejected at publish time. The repository therefore follows the VS Code
versioning convention: odd minors are pre-releases, even minors are stable.

Pushing an odd-minor tag (for example `0.3.0`) runs the `Pre-release` GitHub
Actions workflow. The workflow runs the test suite, builds all
platform-specific pre-release packages through the shared `build-vsix`
workflow, verifies their `SHA256SUMS`, and attaches every VSIX to a GitHub
pre-release. A separate publish job, gated by the `preview` deployment
environment, then publishes the verified packages to the VSCode Marketplace
and Open VSX pre-release channels. Even-minor tags (for example `0.4.0`) run
the `Release` workflow, which reuses the same build and verification steps,
attaches the packages to the stable GitHub release, and publishes through the
`release` deployment environment.

### Building

```bash
cargo build --locked --release -p swlsp-cli
```

Set `SHOPWARE_LSP_VERSION=<version>` to embed a version; otherwise the binary
reports `dev`.

### Testing

Run the tests with:

```bash
cargo test --locked --workspace
```

Benchmarks live in `crates/bench` and run in CI through CodSpeed. They cover
the parsers, the PHP engine, indexing, diagnostics, and editor requests:

```bash
cargo bench -p swlsp-bench
cargo bench -p swlsp-bench --bench requests   # completion, hover, code lenses, saving
```

The `requests` benchmark sends LSP requests to a session on a generated
project of about 700 PHP files. `Typing` cases edit the document before every
request, `Cursor` cases ask about an unchanged document, and `Save` cases
write a file and wait until it is indexed. For latency on a real checkout use
the tools below.

The production indexing composition also has an opt-in real-world suite in
`crates/app/src/tests/real_world`, behind the `integration` feature of
`swlsp-app`. It uses `~/Developer/sw-trunk` by default, or a checkout selected
through `SHOPWARE_LSP_REAL_WORLD_ROOT`, and reports cold indexing, warm no-op,
cache restore, class count, memory, and first/p50/p95 end-to-end JSON-RPC
latency for hover, definition, references, code-action, diagnostic,
document-link, and document-symbol requests. The latency census executes
through an in-memory LSP transport with the production provider composition
and enforces broad interactive budgets:

```bash
SHOPWARE_LSP_REAL_WORLD_ROOT=/path/to/sw-trunk \
  cargo test --release -p swlsp-app --features integration --lib \
  tests::real_world::indexing_main::shopware_trunk_indexing -- --exact --nocapture
```

The same request census can run independently of the broader moving-fixture
feature assertions:

```bash
cargo test --release -p swlsp-app --features integration --lib \
  shopware_trunk_request_latency -- --nocapture
```

The feature keeps ordinary tests and CI independent of a developer-local
Shopware checkout. `mise run rust-test-integration-compile` only compiles it.

Set `SHOPWARE_LSP_TRACE_DIAGNOSTICS=1` when launching the server to log the
elapsed time and finding count of every inspection plus normalization and
total diagnostic-request time. This is intended for profiling a slow document;
leave it unset during ordinary editing to avoid verbose output.

Set `SHOPWARE_LSP_TRACE_PROVIDERS=1` to log per-provider and total timings for
hover, definition, and references requests. This isolates cold or path-specific
framework providers without adding timing overhead during normal requests.

The real-world integration benchmark uses 21 request samples by default. Set
`SHOPWARE_LSP_LATENCY_SAMPLES` to a value of at least 2 for a shorter profiling
run; the first request is reported separately and excluded from p50/p95.

### Updating PHP runtime stubs

Runtime declarations are generated from a pinned
[JetBrains phpstorm-stubs](https://github.com/JetBrains/phpstorm-stubs)
checkout. The server embeds the compact generated catalog and does not parse
the upstream PHP files at startup. Hand-written declarations in
`crates/php-stubs/src/overlay.rs` are a semantic overlay for generics and inference
contracts that are intentionally more precise than native signatures.

To update the catalog, check out the revision recorded in
`crates/php-stubs/data/phpstorm-stubs.lock.json` and run from the repository
root:

```bash
cargo run --release -p swlsp-php-stubs-generate --bin generate-phpstorm-stubs -- \
  -source /path/to/phpstorm-stubs
cargo test -p swlsp-php-stubs -p swlsp-php-stubs-generate
```

The generator writes `crates/php-stubs/data/phpstorm-stubs.msgpack`.

Change the locked revision deliberately in the same commit as the generated
catalog. Generation verifies the checkout revision and is byte-for-byte
deterministic.

At runtime the catalog is materialized by extension bundle. Core PHP bundles
are always loaded, while Composer `require` and `require-dev` entries named
`ext-*` select optional bundles. VS Code settings
`shopwareLSP.phpExtensions` and `shopwareLSP.disabledPhpExtensions` can add
undeclared runtime extensions or record extensions known to be unavailable.
Composer `config.platform` entries set to `false` are also treated as explicit
disables. The server only emits `php.extension` when it has that negative
runtime evidence; an optional extension omitted from Composer is not assumed
to be unavailable.

### Project configuration

Shopware LSP reads the committed project configuration from
`.config/shopware-lsp.yaml`. The same configuration is used by editor
sessions and CLI commands, so diagnostic policy does not need to be duplicated
in CI. VS Code user and workspace settings are local overrides; explicit CLI
flags such as `check --severity` and `check --fail-on` take final precedence.

```yaml
# yaml-language-server: $schema=https://raw.githubusercontent.com/shopware/shopware-lsp/main/crates/projectconfig/schema.json
version: 1
php:
  extensions: [redis]
  disabledExtensions: []
  # Format `<?php declare(strict_types=1);` as one line, as Shopware does.
  declareOnOpeningTag: true
  # Split PHP lines at 120 characters, not at the recommended 80.
  lineWidth: 120
shopware:
  targetVersion: "6.7"
  # Tables a repository search may load in full without a finding.
  smallEntities:
    add: [swag_shop_finder]
    remove: [country]
features:
  codeLens: false
  phpParameterHints: false
  phpReferenceHints: true
  phpClosureParameterHints: true
indexing:
  # Zero disables this configurable ceiling; the parser limit remains.
  maxFileSizeMiB: 8
  exclude:
    - "**/generated/**"
    - custom/plugins/LegacyPlugin/**
mcp:
  tools:
    shopware_apply_code_action: false
    shopware_entity_schema_write: false
domains:
  symfony.doctrine: false
diagnostics:
  enabled: true
  inspections:
    shopware.admin.migration: false
  rules:
    php.arguments: error
    admin.component.unknown-instance-member: off
  overrides:
    - files: [src/Generated/**]
      enabled: false
    - files: [custom/plugins/FroshTools/**]
      rules:
        php.arguments: off
check:
  severity: warning
  failOn: error
```

Third-party code is not checked: a file below a `vendor`, `vendor-bin` or
`node_modules` directory, at any depth, reports no diagnostics, because its
findings are not the project's to fix. The files are still indexed. An
override that matches the file and sets `enabled: true` checks it again, for
example a package developed in place:

```yaml
diagnostics:
  overrides:
    - files: [vendor/acme/**]
      enabled: true
```

Version-gated rules use the installed Shopware version (or
`shopware.targetVersion`). For an extension that states its supported range in
`composer.json`, such as `"shopware/core": "~6.6.0 || ~6.7.0"`, a rule whose
fix only works from a certain version on uses the oldest supported version
instead. The upgrade migrations, the `sw-*` to `mt-*` component migrations,
`admin.state.deprecated`, `storefront.plugin-system.import` and
`scss.variable.prefer-css-variable` are therefore not reported in a plugin
that still supports a version before them, and `admin.vue-i18n.tc-deprecated`
leaves a `$tc()` call with a count alone there. This applies to the workspace
root when it is an extension, and to `custom/plugins/*` and
`custom/static-plugins/*`. An explicit `shopware.targetVersion` overrides it
for every file.

`shopware.smallEntities` adjusts which tables
`shopware.php.repository.unbounded_search` lets a search load in full. Built
in are configuration tables that stay small in every shop: `app`,
`app_action_button`, `app_payment_method`, `country`, `currency`,
`custom_field_set`, `customer_group`, `delivery_time`, `document_type`,
`integration`, `language`, `locale`, `mail_template_type`, `number_range`,
`number_range_type`, `payment_method`, `plugin`, `sales_channel`,
`sales_channel_type`, `salutation`, `scheduled_task`, `shipping_method`,
`snippet_set`, `state_machine`, `state_machine_state`, `tax`, `tax_provider`,
`theme` and `unit`. `add` names further entities, typically small tables of the
project; `remove` takes a built-in one out where it is large. The entity of a
search is read from the collection its repository is typed with
(`EntityRepository<AppCollection>`) or else from the name of the variable
(`$this->appRepository`); a search whose entity cannot be told is reported.
Changing the lists takes effect after a restart.

Unspecified values inherit the built-in defaults, which keep all current
features, MCP tools, domains, indexing, and diagnostics enabled. Diagnostic rule values
are `off`, `hint`, `information`, `warning`, or `error`. Disabling a complete
inspection skips its analyzer; disabling every rule in an inspection has the
same optimization. Domain dependencies cascade off, so disabling PHP also
disables PHP-backed Symfony and Twig domains.

`indexing.exclude` contains workspace-relative glob patterns. Excluded files do
not enter persistent indexes or workspace-wide results, while explicitly open
documents remain available for document-local language features. Patterns use
forward-slash paths and support `*`, `?`, `**`, brace alternatives such as
`*.{php,twig}`, and character classes such as `[0-9]`. Absolute paths and `..`
components are rejected. Changing exclusions requires a server restart and
invalidates the structurally incompatible workspace cache.

`indexing.maxFileSizeMiB` defaults to `8`. Larger source files are skipped
before reading or parsing and are listed by `shopware-lsp info --stats`. Set it to `0`
to disable the configurable ceiling; files outside the parser's 32-bit source
range are always rejected. The corresponding local VS Code override is
`shopwareLSP.indexing.maxFileSizeMiB`. Changing the limit requires a server
restart.

Shopware extensions may commit their own
`.config/shopware-lsp.yaml`, for example
`custom/plugins/FroshTools/.config/shopware-lsp.yaml`. Nested files are
diagnostics-only and apply to their containing directory. Their `files`
patterns are relative to the extension root, so the same file works when the
extension is installed in a project or opened as its own repository. Scoped
configuration is applied from the workspace root toward the nearest extension;
VS Code-local overrides apply last. Patterns use the same glob syntax described
above.

The VS Code command `Shopware: Configure Language Server…` provides searchable
feature, domain, inspection, and rule controls and can write either the shared
project file or a local editor override. Diagnostic and request-time feature
changes apply live. Indexing, domain, PHP extension, and target-version changes
prompt for a language-server restart and invalidate structurally incompatible
workspace caches. `Shopware: Open Configuration…` opens or creates the root or
extension-local file. Every Shopware diagnostic also offers a configuration
quick fix for suppressing its rule—or all diagnostics—for a file, directory,
extension, or workspace.

For CI, `shopware-lsp info --json` validates and prints the effective configuration.
`shopware-lsp check` fails before indexing when the committed configuration is
invalid. Its command-line severity flags override the `check` defaults from the
file; use `--fail-on off` to explicitly suppress the configured failure threshold
for one invocation.

For a resource-only measurement without the feature assertions, run the
index profile harness
(`crates/app/src/tests/real_world/index_profile.rs`) through the operating
system's resource counter:

```bash
SHOPWARE_LSP_REAL_WORLD_ROOT=/path/to/sw-trunk /usr/bin/time -v \
  cargo test --release -p swlsp-app --features integration --lib \
  shopware_trunk_indexing_profile -- --nocapture
```

Build the test binary first (`cargo test --no-run ...`) so compilation does not
count toward the measured resources. The profile reports construction, cold
and warm scan time, current and peak RSS, and cache size. Set
`SHOPWARE_LSP_PROFILE_CACHE_DIR` to keep the cache in a chosen directory,
`SHOPWARE_LSP_PROFILE_REVERSE_REFERENCES=1` to additionally report the
one-time cost of constructing the lazy PHP reverse-reference index, and
`SHOPWARE_LSP_PROFILE_SEMANTIC_STORAGE=1` to report compact PHP graph
cardinality. `SHOPWARE_LSP_PROFILE_WORKERS` overrides indexing concurrency for
comparative resource measurements. The production scanner defaults to three
quarters of the cores, at most eight workers, plus one writer thread.

For end-to-end comparisons of two server binaries, `scripts/bench/lsp_bench.py`
drives a server over stdio with a fixed request mix on a real checkout and
records index time, RSS, per-request latency, and a response hash;
`scripts/bench/compare.py` diffs two runs. Run the servers one after the
other, never concurrently, and use isolated cache directories.

On a Shopware checkout, the November 2026 run of that benchmark measured
21.5 s cold index, 333 MiB RSS after indexing, 759 MiB peak, and 125.7 s for
the full request mix. These are local reference numbers, not timing
guarantees.

### CI/CD

This project uses GitHub Actions for continuous integration:

- Tests (`cargo test` on Linux, macOS, and Windows, plus the VS Code and Zed
  suites) run on every push and pull request
- Formatting and linting use `cargo fmt --check` and
  `cargo clippy -D warnings`; the third-party notices must be up to date
- The real-world integration suite is compiled and the release server is
  built for verification
- CodSpeed tracks the `crates/bench` benchmarks

## License

[MIT License](../LICENSE)
