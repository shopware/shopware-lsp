# Contributing

Thanks for your interest in contributing.

- [Before you start](#before-you-start)
- [Set up](#set-up)
- [Make a change](#make-a-change)
- [Test](#test)
- [Open a pull request](#open-a-pull-request)
- [What CI does](#what-ci-does)

## Before you start

**Small fixes** can go straight to a pull request: typos, broken links, small documentation
improvements and bug fixes with a clear test or reproduction.

**For anything larger, please open an issue first.** This includes new file types, new Twig, XML,
YAML or PHP constructs, and large refactors. It helps us agree on the direction and avoids duplicate
work. A draft pull request is welcome if it helps to explain the idea.

## Set up

You need [mise](https://mise.jdx.dev/) 2026.8.16 or newer, [rustup](https://rustup.rs) and a C
compiler. In the root of the repository, run:

```sh
mise install       # install Node.js, Python and the build cache
mise run build     # build target/release/shopware-lsp
mise tasks         # list all tasks
```

Rustup installs the pinned Rust version on first use.

### Try your build in an editor

- **VS Code:** run the extension from `editors/vscode`. It finds `target/release/shopware-lsp` on its
  own. In an installed extension, set `shopwareLSP.serverPath`.
- **Other editors:** point the LSP client at `target/release/shopware-lsp`.

Server logs are in the **Shopware Language Server** output channel in VS Code, and in `:LspLog` in
Neovim.

### The build cache

Mise runs Cargo through [Mr. Boxington](https://mr-boxington.jdx.dev/setup) (`mbx`), which shares
compiled code between worktrees. Its first build can move your `target/` directory into the cache and
leave a link. Set `MBX_TARGET_VIEWS=0` before building to keep the directory in place.

To run a single command with the same environment, use
`mise exec -- cargo test -p swlsp-twig`.

## Make a change

Branch from `main`.

- [How the server works](docs/README.md#for-contributors), with a table of
  [where to start](docs/README.md#where-to-start)
- [AGENTS.md](AGENTS.md): the rules and checklists that all changes follow

| After you changed | Run |
|---|---|
| Rust code | `mise run rust-fmt` |
| Dependencies | `mise run notices`, to update `THIRD_PARTY_NOTICES.md` |
| Inspections or their help | `SHOPWARE_LSP_UPDATE_REFERENCE=1 cargo test -p swlsp-app inspection_reference`, to update `docs/inspections.md` |

## Test

Add or update tests for bug fixes and new behavior. While you work, run only what you need:

```sh
cargo test -p swlsp-cli mcp      # tests of one crate whose name contains "mcp"
```

Before you open a pull request:

```sh
mise run rust-check     # formatting, Clippy and all Rust tests
mise run check          # also the VS Code, Zed and PhpStorm clients
```

`mise run vscode-test` runs only the VS Code tests. The VS Code tasks install packages when they are
missing or changed. For a clean install, use `mise run --force vscode-install`.

### Writing tests

Tests own their fixtures. Create directories with `tempfile::tempdir()`, and point
`SHOPWARE_LSP_CACHE_DIR` (`swlsp_app::CACHE_DIR_ENV`) at a temporary directory, so that nobody's cache
is touched. The helpers in `crates/cli/src/tests/common.rs` do this once for each test binary. Tests
that change other environment variables must not run at the same time as tests that read them.

### Measuring

Build first with `cargo test --no-run`, so that compiling is not measured. Repeat measurements, compare
revisions in both orders, and keep other builds idle. See
[Benchmarks and stubs](docs/internals/development.md) for the tools.

## Open a pull request

Target `main` and describe:

- what changed, and why
- how you tested it, with the editor and the type of project (platform, production template, plugin, app
  or plain Symfony)
- the related issue or discussion

Smaller pull requests are easier to review and merge.

Maintainers may ask for changes, suggest another direction, or decline a pull request that was not
discussed before. That is not personal. It keeps the project consistent.

## What CI does

- **Test** needs the Rust tests on Linux, macOS and Windows, and the `Lint` job.
- **Lint** checks formatting, Clippy and `THIRD_PARTY_NOTICES.md`.
- **CodSpeed** runs the benchmarks in `crates/bench` when Rust code or its build inputs change. It is
  skipped for changes that only touch `editors/` or `docs/`.
- A separate workflow builds the release binaries.

A new push cancels the running tests and benchmarks of its pull request. Runs on `main` are independent.

Each kind of job has its own Cargo cache on `main`, built with `mbx`. CI turns incremental compilation off
to leave room for all platforms. Benchmarks run in
CodSpeed's simulation mode, so that results do not depend on the machine.
