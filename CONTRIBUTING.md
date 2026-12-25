# Contributing to the Shopware LSP

Thanks for your interest in contributing.

## Before opening a pull request

Small fixes can go straight to a PR. Examples:

- typo fixes
- broken links
- small documentation improvements
- obvious bug fixes with a clear test or reproduction

For anything larger, please open an issue first and describe what you want to change before starting implementation. This includes things like support for new file types or new Twig/XML/YAML/PHP constructs, and large refactors. Doing this helps us confirm the direction, avoid duplicate work, and keep the project maintainable.

A draft PR is welcome if it helps explain the idea, but feature PRs should generally be discussed before they are reviewed or merged.

## Pull requests

When opening a PR, please include:

- what changed
- why it changed
- how it was tested, including which editor(s) and which project type
  (platform, production template, plugin, app, plain Symfony)
- any related issue or discussion

Please keep PRs focused. Smaller PRs are easier to review and merge.

## Development

Branch from `main` and target `main` with your pull request.

### Local tooling

Install [mise](https://mise.jdx.dev/) 2026.8.16 or newer, rustup and a C
compiler for bundled SQLite. Run these commands from the repository root.

```sh
mise install           # Install the pinned Node.js, Python and mbx versions
mise tasks             # List tasks from mise.toml
mise run rust-check    # Check the Rust workspace before submitting
mise run check         # Also validate the VS Code and Zed clients and the PhpStorm contract
```

Rustup reads the server and Zed toolchains from their respective
`rust-toolchain.toml` files. The VS Code tasks run `npm ci` when dependencies
are missing or the package files change. For a clean install, use
`mise run --force vscode-install`. Mise installs cargo-about, vsce and
GoReleaser Pro when you run the tasks that need them.

Mise wraps Cargo with [Mr. Boxington](https://mr-boxington.jdx.dev/setup)
to reuse compiled artifacts across worktrees. Its first build can move an
existing `target/` into the cache and leave a symlink. Set
`MBX_TARGET_VIEWS=0` before building to keep the directory in place.
Tasks load the project environment automatically. For individual commands
outside an activated shell, use `mise exec -- cargo test -p swlsp-twig`.

Add or update tests for bug fixes and new behavior.

### Running and measuring tests

Use a crate and a test-name filter while iterating, then run the full suite
before submitting backend changes:

```sh
cargo test -p swlsp-cli mcp
mise run rust-test
mise run rust-test-integration-compile
mise run vscode-test
```

The VS Code `test` command type-checks and compiles once, then runs every
`test/*.test.js` file. The individual `test:*` commands still compile before
running their selected tests.

For timing comparisons, build the test binaries first (`cargo test --no-run`)
so compilation and execution are measured separately, repeat measurements in
both revision orders, and keep other builds and tests idle while measuring.

Tests must own their fixtures: create temporary roots with
`tempfile::tempdir()` and point `SHOPWARE_LSP_CACHE_DIR`
(`swlsp_app::CACHE_DIR_ENV`) at a temporary directory instead of the
developer's cache. The CLI test helpers in `crates/cli/src/tests/common.rs` do
this once per test binary; tests that change other environment variables must
not run concurrently with readers of the same variable.

CI uses mbx for all Rust builds. The workspace tests and integration suite
compile on Linux, macOS and Windows. Tests, lint, CodSpeed and each release
target have separate Cargo caches on `main`. The Zed job shares one mbx
object cache across the extension and server workspaces. CI disables
per-commit incremental state to leave room for all platforms. Local builds
keep their usual mbx settings.

The `Lint` job checks formatting, Clippy and `THIRD_PARTY_NOTICES.md`.
The `Test` check requires both the Rust test matrix and `Lint` to pass.
The separate binary workflow builds the release artifacts.

New revisions of a pull request supersede running tests and benchmarks for
that PR. Merges to `main` run independently. CodSpeed runs only in
`shopware/shopware-lsp`, including pull requests from forks. It uses a fixed
`m8g.large` RunsOn runner for comparable wall-time measurements. Changes to
the Rust workspace, its build inputs or the benchmark workflow trigger the
benchmarks in `crates/bench`. Changes confined to `editors/` or `docs/` skip CodSpeed.

### Formatting and dependency changes

Run `mise run rust-fmt` to format Rust sources. After changing dependencies,
run `mise run notices` to regenerate `THIRD_PARTY_NOTICES.md`. Use
`mise run notices-check` to check it without writing to the working tree.

### Running your build in an editor

Build the binary and point your LSP client at it instead of the released one:

```sh
mise run build   # then use target/release/shopware-lsp
```

Server logs go to the client's LSP output channel — the VS Code "Shopware Language Server" channel, or `:LspLog` in Neovim.

## Reviews

Maintainers may ask for changes, suggest a different direction, or decline a PR if the approach was not discussed beforehand. That is not personal; it is how we keep the project consistent and sustainable.
