# Benchmarks and stubs

Setup, everyday commands and tests are in [CONTRIBUTING.md](../../CONTRIBUTING.md). This page
covers the tools you need less often.

- [Benchmarks](#benchmarks)
- [Tests on a real Shopware checkout](#tests-on-a-real-shopware-checkout)
- [Measuring index resources](#measuring-index-resources)
- [Comparing two builds](#comparing-two-builds)
- [Tracing slow requests](#tracing-slow-requests)
- [Updating PHP runtime stubs](#updating-php-runtime-stubs)

## Benchmarks

Benchmarks live in `crates/bench` and run in CI through CodSpeed. They cover the parsers, the
PHP engine, indexing, diagnostics and editor requests.

```bash
cargo bench -p swlsp-bench
cargo bench -p swlsp-bench --bench requests   # completion, hover, code lenses, saving
```

The `requests` benchmark sends LSP requests to a session on a generated project of about 700
PHP files. `Typing` cases edit the document before every request, `Cursor` cases ask about an
unchanged document, and `Save` cases write a file and wait until it is indexed.

## Tests on a real Shopware checkout

The suite in `crates/app/tests/real_world` is behind the `integration` feature, so ordinary
tests and CI do not need a checkout. It uses `~/Developer/sw-trunk`, or the path in
`SHOPWARE_LSP_REAL_WORLD_ROOT`. It reports indexing time, memory, and the latency of typical
requests, and enforces broad limits.

```bash
SHOPWARE_LSP_REAL_WORLD_ROOT=/path/to/sw-trunk \
  cargo test --release -p swlsp-app --features integration --test real_world \
  -- --exact indexing_main::shopware_trunk_indexing --nocapture
```

Run only the latency measurement with:

```bash
cargo test --release -p swlsp-app --features integration --test real_world \
  shopware_trunk_request_latency -- --nocapture
```

It takes 21 samples of each request. Set `SHOPWARE_LSP_LATENCY_SAMPLES` to 2 or more for a
shorter run. The first request is reported separately and is not part of p50 and p95.

`mise run rust-test-integration-compile` only compiles the suite.

## Measuring index resources

Build the test binary first with `cargo test --no-run`, so that compilation does not count.

```bash
SHOPWARE_LSP_REAL_WORLD_ROOT=/path/to/sw-trunk /usr/bin/time -v \
  cargo test --release -p swlsp-app --features integration --test real_world \
  shopware_trunk_indexing_profile -- --nocapture
```

It reports cold and warm scan time, current and peak memory, and cache size.

| Variable | Effect |
|---|---|
| `SHOPWARE_LSP_PROFILE_CACHE_DIR` | Keeps the cache in this directory |
| `SHOPWARE_LSP_PROFILE_WORKERS` | Sets the number of indexing workers |
| `SHOPWARE_LSP_PROFILE_REVERSE_REFERENCES=1` | Also reports the cost of the PHP reverse-reference index |
| `SHOPWARE_LSP_PROFILE_SEMANTIC_STORAGE=1` | Also reports the size of the PHP graph |

The scanner uses three quarters of the cores by default, at most eight workers, plus one writer
thread.

## Comparing two builds

`scripts/bench/lsp_bench.py` sends a fixed mix of requests to a server on a real checkout. It
records index time, memory, latency and a hash of the responses.

```bash
scripts/bench/lsp_bench.py --server BIN --root ~/shopware --out A.json
scripts/bench/compare.py A.json B.json
```

Run the servers one after the other, with separate cache directories.

For reference, the run on a Shopware checkout in November 2026 measured 21.5 s for a cold index,
333 MiB of memory after indexing (759 MiB peak) and 125.7 s for the full request mix. These are
local numbers, not guarantees. See also the [performance reviews](performance-review.md).

## Tracing slow requests

Set these when you start the server. Leave them unset during normal work, because the output is
verbose.

| Variable | Logs |
|---|---|
| `SHOPWARE_LSP_TRACE_DIAGNOSTICS=1` | Time and number of findings of every inspection |
| `SHOPWARE_LSP_TRACE_PROVIDERS=1` | Time of every provider for hover, definition and references |

## Updating PHP runtime stubs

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
