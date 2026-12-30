# Command line

The `shopware-lsp` binary runs the editor's analysis in a terminal. It uses the
same index, diagnostics and refactorings as your editor.

- [Commands](#commands)
- [Which projects it runs in](#which-projects-it-runs-in)
- [Checking code](#checking-code): [output](#output-and-exit-code),
  [preparing the project](#preparing-the-project),
  [fixing](#fixing-findings), [selected rules](#checking-selected-rules),
  [baselines](#baselines), [CI reports](#reports-for-ci)
- [Formatting](#formatting)
- [Asking the language server](#asking-the-language-server)
- [Index and cache](#index-and-cache)
- [Troubleshooting and profiling](#troubleshooting-and-profiling)

## Commands

| Command | What it does |
|---|---|
| `check PATH…` | Reports the editor's findings. `--fix` applies the safe fixes |
| `format PATH…` | Shows formatting changes as a diff. `--write` applies them |
| `lsp …` | Asks what an editor would ask: definition, references, hover, rename and more |
| `index` | Builds or updates the index. `--force` rebuilds it |
| `info` | Shows the detected project and the configuration in effect |
| `cache` | Lists or clears the index caches on this machine |
| `mcp` | Starts the [MCP server for AI agents](ai-agents.md) |
| `serve` | Starts the language server. This is the default without a command |
| `version`, `licenses`, `help` | Prints the version, the third-party licenses, or the help for a command |

```bash
shopware-lsp check src tests
shopware-lsp --root /path/to/project check src
shopware-lsp help check
```

These conventions hold everywhere:

- Global flags such as `--root` and `--json` work before or after the command.
  Flags are GNU-style (`--root DIR` or `--root=DIR`).
- Positions are one-based: `file:line:column`.
- `check` and `info` print readable text, or JSON with `--json`. The `lsp`
  requests always print JSON.
- Commands that change source files show a diff first and write only when asked.
- `--color auto|always|never` controls colors. `auto` colors terminals only.
  `NO_COLOR`, `FORCE_COLOR` and `CLICOLOR_FORCE` are respected.

## Which projects it runs in

Commands run only in a recognized Shopware or Symfony project, so that unrelated
code is never indexed. A project is recognized by any of these in its root:

- Shopware Composer metadata or an app manifest
- `symfony/framework-bundle` or `config/bundles.php`
- a `.config/shopware-lsp.yaml` file

Run `shopware-lsp info` to see what was detected and why. For an unusual project,
add the configuration file or pass `--allow-unsupported-project`.

| `info` flag | Effect |
|---|---|
| `--stats` | Adds index, cache and memory statistics |
| `--json` | Prints the complete effective configuration, and fails when it is invalid |
| `--project-only` | Only detects the project, without opening the workspace |

## Checking code

```bash
shopware-lsp check src custom/static-plugins
```

`check` takes files and directories, which may overlap. It uses up to four
workers. Set another number with `--workers`.

Defaults for the severity flags can be set in the
[project configuration](configuration.md#check-defaults).

### Output and exit code

On a terminal, findings are grouped by file. In a pipe or a CI log, there is one
line for each:

```text
path:line:column: severity: message [code]
```

| Flag | Effect |
|---|---|
| `--format pretty` or `concise` | Chooses the layout explicitly |
| `--severity LEVEL` | Hides findings below this severity |
| `--fail-on LEVEL` | Exits with 1 from this severity on. The default is `error`, and `off` never fails |
| `--json` | Prints JSON with full file URIs |

- `--severity` filters first. `--fail-on hint` finds nothing new while the severity
  still hides hints, so set both.
- Paths are relative to the current directory, or to the project root for files
  outside of it.
- Findings go to standard output in path order. The summary goes to standard
  error.
- Code below `vendor`, `vendor-bin` and `node_modules` is not checked. See
  [third-party code](configuration.md#third-party-code) to change that.

### Preparing the project

`check` can only judge what it can see. Run it in a complete project:

1. **Install the dependencies**: `composer install`, and `npm ci` for the
   Administration and Storefront. Without them, classes, components and snippets
   are reported as undefined.
2. **Put an extension into a Shopware project**, such as
   `custom/plugins/MyPlugin`, when it only requires `shopware/core`.
3. **Compile the container once**, for example with `bin/console cache:warmup`.
   Bundles register services and parameters at compile time. Without a compiled
   container, missing services and parameters are not reported.

`check` prints a note when packages or the container are missing.

Any debug container in `var/cache/<env>/*DebugContainer.xml` works. The `dev`
one is preferred, then the newest. Parameters of a bundle that is not part of
that container, such as a plugin that is not installed, are not reported.

In the Shopware repository itself, `bin/ci` also compiles the container. Run
`node copy-to-vendor.js` there too, so that Bootstrap's SCSS variables are found.

### Fixing findings

Findings that `check` can fix end in `[fixable]`.

```bash
shopware-lsp check --fix src
git diff
```

`--fix` applies the fixes, and reports and counts only what is left. A finding is
fixable when there is exactly one preferred fix, and that fix only edits the
checked file. For everything else, such as creating a template or changing
`services.xml`, use your editor or [`lsp codeaction`](#changing-code).

### Checking selected rules

`--only` limits a run to particular rules. It can be repeated and takes
comma-separated values. A value is a rule ID or a prefix ending in `.*`.

```bash
shopware-lsp check --only php.unusedImport --fix src
shopware-lsp check --only 'twig.html.*' --only php.deprecated src
```

- Selected rules are reported at any severity, unless you pass `--severity`.
- Rules that are off by default are turned on for the run. A rule that the project
  configuration sets to `off` stays off.
- An unknown rule is an error.
- All rules are still analyzed, so the run is not faster.

The [inspection list](inspections.md) has every rule ID.

### Baselines

A baseline hides existing findings, so that only new ones fail the build.

```bash
shopware-lsp check --update-baseline src
```

This writes `.config/shopware-lsp-baseline.yaml` with the number of findings for
each rule and file. Commit it.

```yaml
src/Service/Foo.php:
  php.undefined: 2
```

Later checks hide these findings in every format, and the summary counts them.
`--no-baseline` shows them again. Editors always show them.

- **More findings than recorded:** all findings of that rule in the file are
  reported, because it is unknown which one is new.
- **Fewer findings:** `check` says so and passes. Run `--update-baseline` again to
  lower the numbers.
- **Updating** replaces the entries of the checked files and drops files that no
  longer exist. With `--only`, just the selected rules change. Use the same
  `--severity` as in CI.
- **Extensions** in `custom/plugins`, `custom/static-plugins` and `custom/apps`
  have a baseline of their own, in their own `.config` directory. A baseline that
  already exists in a parent directory is used instead.
- **Setup:** create the baseline in the same setup as in CI. The command refuses to
  run without the project's dependencies, because most findings would be wrong.

### Reports for CI

[Checking extensions in CI](ci.md) has complete pipelines for GitHub, GitLab and
Bitbucket.

**GitHub Actions** needs no flag. `check` detects the job and prints annotations,
which appear on the lines of the pull request:

```yaml
- run: shopware-lsp check src
```

Errors and warnings keep their level, and the rest become notices. GitHub shows
up to 10 annotations of each level per step and 50 per job. The job log has all
findings. Pass `--format github` to get this output elsewhere.

**GitLab** reads a Code Quality report from a file:

```bash
shopware-lsp check --format gitlab src > gl-code-quality-report.json
```

Errors are `major`, warnings `minor` and the rest `info`. The readable findings go
to standard error.

In both, paths are relative to the repository that contains the file. This also
works for an extension that is checked out inside a Shopware project.

## Formatting

```bash
shopware-lsp format src              # show a diff
shopware-lsp format --write src      # change the files
shopware-lsp format --check src      # list unformatted files
```

It formats PHP, Twig, JSON, JavaScript, TypeScript, CSS and SCSS. The first and
last form exit with 1 when a file is not formatted, so they can guard a CI job.

- Files with syntax errors are left as they are.
- Other file types and paths excluded in the configuration are skipped.
- `--indent-width COUNT` (default 4) and `--use-tabs` set the indentation. They do
  not apply to PHP.
- `--json` prints `{ "written", "files", "changed" }`.

See [Formatting](features/formatting.md) for the styles.

## Asking the language server

`shopware-lsp lsp` sends the requests an editor would send. Run
`shopware-lsp lsp --help` for the full list.

### Finding code

```bash
shopware-lsp lsp definition src/Controller.php:24:18
shopware-lsp lsp type-definition src/Controller.php:24:18
shopware-lsp lsp declaration src/Controller.php:24:18
shopware-lsp lsp references src/Controller.php:24:18
shopware-lsp lsp call-hierarchy src/Controller.php:24:18
shopware-lsp lsp workspace-symbol customer.detail
```

| Request | Answers |
|---|---|
| `definition` | Where something is defined. For a variable, where it is assigned |
| `type-definition` | The class of a variable, property or call. A union has several |
| `declaration` | The interface or abstract method that a method implements |
| `call-hierarchy` | Who calls a function or method, and what it calls |
| `workspace-symbol` | Symbols by name. It reads the existing index. Add `--fresh` to check the files first |

`inlay-hints` and `semantic-tokens` print the hints and highlighting of a file.
Token modifiers are reported as bits in this order: `declaration`, `readonly`,
`static`, `abstract`, `deprecated`, `modification`, `defaultLibrary`.

### Changing code

```bash
shopware-lsp lsp codeaction --kind quickfix src/Controller.php:24:18
shopware-lsp lsp codeaction --kind refactor.extract --end-line 30 --end-column 1 src/Controller.php:24:1
shopware-lsp lsp rename -d src/Controller.php:24:18 NewName
shopware-lsp lsp move-class src/Order.php src/Domain/Order.php
```

`codeaction` lists the available actions. Add `--title REGEX --exec` to run one.
`codeaction --exec`, `rename` and `move-class` print a diff. Add `--write` (`-w`)
to change the files.

### Everything else

`lsp execute` lists the `shopware/…` requests behind the browsers and generators,
and `lsp request` sends any raw JSON-RPC request. See
[custom commands](custom-commands.md).

## Index and cache

The first command in a project builds an index in a local cache. Later runs only
read what changed.

```bash
shopware-lsp index                  # update the index
shopware-lsp index --force          # rebuild it
shopware-lsp cache                  # list the caches of all projects
shopware-lsp cache clear            # delete the cache of this project
shopware-lsp cache clear --stale    # delete caches no longer needed
shopware-lsp cache clear --all      # delete all of them
```

`--stale` removes caches of projects that are gone, and outdated or unidentified
ones not written for a week. `--dry-run` shows what would be deleted. A cache that
a running server uses is kept. Stop the server first, or use `index --force`.

Set `SHOPWARE_LSP_CACHE_DIR` to store the caches somewhere else.

In VS Code, use **Shopware: Clear Index Cache…**.

## Troubleshooting and profiling

| Flag or variable | Effect |
|---|---|
| `-v` | Prints progress lines instead of the status line |
| `--profile-cpu FILE` | Writes a CPU profile. Needs a build with the `cpu-profile` feature |
| `serve --logfile FILE` | Writes the server's log to a file |
| `serve --rpc-trace` | Writes all JSON-RPC messages to standard error |
| `serve --listen ADDR` | Serves one client over TCP, or a Unix socket with `unix;PATH` |
| `serve --debug ADDR` | Opens a profiling endpoint |
| `SHOPWARE_LSP_TRACE_DIAGNOSTICS=1` | Logs the time of every inspection |
| `SHOPWARE_LSP_TRACE_PROVIDERS=1` | Logs the time of hover, definition and references |
