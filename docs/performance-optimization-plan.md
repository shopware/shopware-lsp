# Indexing, Parsing, and Memory Optimization Plan

Baseline profiling pass conducted on commit `467cffe` (`perf(parser): compact lexer tokens and stream events into Rowan`) against a real-world Shopware checkout (`~/Developer/sw-trunk`: 55,380 indexed files / 371.7 MiB, 21 skipped oversized files, 29 indexers) on macOS ARM64 (16 CPUs).

## 1. Measured Baselines

### Process Wall Time & Memory (`~/Developer/sw-trunk`)

Measured with isolated `SHOPWARE_LSP_CACHE_DIR` directories via `/usr/bin/time -l`, `vmmap -summary`, `heap -s`, and `malloc_history` (`MallocStackLogging=lite`).

| Workload | Wall Time | Peak / Live RSS | Peak / Live Phys Footprint | Live Heap / Alloc Count / Frag |
| --- | ---: | ---: | ---: | --- |
| **Cold `index`** | 10.10 s (7.63 s indexing, 8.59 s ready) | 586.1 MiB | 418.1 MiB | — |
| **Warm `index`** | 1.25 s (426 ms ready, 44 ms indexing) | 318.0 MiB | 300.2 MiB | — |
| **Cold `serve`** (idle after ready) | 8.33 s ready (0.16 s init) | 582.8 MiB | 410.2 MiB | 265.8 MiB · 1,160,046 allocs · **170.5 MiB (40%) frag** |
| **Warm `serve`** (idle after ready) | 1.12 s ready (0.69 s init) | 289.5 MiB | 235.3 MiB | 200.2 MiB · 829,605 allocs · 28.6 MiB (13%) frag |

On-disk cache footprint after cold index: `indexes.db` 288 MiB, `file_scanner.db` 16 MiB, `phar-sources` 20 MiB.

### Warm `serve` Live Heap Breakdown (`malloc_history -callTree`, 215.0 MiB tracked)

| Subsystem | Live Heap | Share | Dominant Allocations |
| --- | ---: | ---: | --- |
| `PhpIndex::restore` | 133.7 MiB | 62.2% | `PackedReferences` 35.7 MiB, `PackedSymbol`s 21.5 MiB, `Atom` chunks 22.2 MiB, `PackedDocument::canonicalize` / `Type` detacher 16.8 MiB, `PackedIndex` 15.4 MiB, `Arc<PackedDocument>` + `BTreeMap` 10.0 MiB, `SymbolHierarchy`/other 10.6 MiB, SQLite reader 1.5 MiB |
| `CompiledCatalogIndex` | 64.1 MiB | 29.8% | `compiled_container_index` 50.9 MiB (250k allocs), `compiled_route_index` 13.2 MiB (109k allocs) |
| `file_scanner.db` page cache | 9.1 MiB | 4.2% | SQLite `pcache1Alloc` (`PRAGMA cache_size=-8192`) |
| Duplicate path caches | 3.9 MiB | 1.8% | `AssetIndex` (`DataIndexer::cache.paths` 1.6 MiB + `AssetIndex::tracked` 1.6 MiB) + other startup callers |
| Other | 4.2 MiB | 2.0% | Miscellaneous index metadata, server state |

### Cold vs Warm PHP Semantic Storage (`SHOPWARE_LSP_PROFILE_SEMANTIC_STORAGE=1`)

| Metric | Cold Index | Warm Start | Delta |
| --- | ---: | ---: | ---: |
| Documents | 32,723 | 32,723 | 0 |
| Symbols | 279,385 | 279,385 | 0 |
| References | 1,718,704 | 1,718,704 | 0 |
| Eager `SymbolDetail`s | 139,644 | 3,650 (stubs only) | **+135,994** |
| Lazy `SymbolDetail`s | 0 | 135,994 | -135,994 |
| Parameters / Signatures / Metadata | 166,658 / 22,506 / 67,800 | 4,308 / 378 / 3,515 | **+248,763** |
| Estimated graph bytes | 108.6 MiB | 76.4 MiB | **+32.2 MiB** |
| Global `Atom` count | 725,456 | 358,166 | **+367,290** |
| Estimated `Atom` table bytes | 48.4 MiB | 22.2 MiB | **+26.2 MiB** |

### CPU Profile Summary (`/usr/bin/sample`)

- **Cold `lsp-background` wall time (3,572 samples @ 2 ms)**:
  - `run_workers`: 63.7% (2,275)
  - `PhpIndex::settle_indexing_batch`: 14.7% (525; 248 = 6.9% in `Snapshot::from_packed_with`)
  - `end_bulk_population` (FTS4 + priority index): 9.2% (328)
  - `ignore::WalkParallel` discovery: 4.5% (159)
  - `end_indexing_batch` (`Snapshot::from_packed_with`): 4.1% (145)
  - `materialize_phar_sources` + `scan_file_states`: 3.4% (120)
- **Cold `writer` thread (2,273 samples)**:
  - `index_with_store`: 61.9% (1,407) — `index_file` 57.2% (`AdminComponentIndexer` 25.5%, `PhpIndex` 19.6%, `TwigIndexer` 13.3%, `AssetIndex` 8.4%, `Style` 5.7%), `Mutation::commit` 28.3% (SQLite commit 269 + `after_commit` callbacks 121 of which `PhpIndex` detacher is 94), `WorkspaceSymbolCatalog::replace_rows_in` 12.2%
  - Idle waiting on workers: 37.4% (850)
- **Cold `finisher` thread (2,274 samples)**:
  - 15.7% (356) dropping `ParsedFile` (`OnceLock<Option<Tree>>` -> `rowan::GreenNode::drop_slow`)
- **Cold 8 worker threads (`process_batch` = 14,514 samples; +3,678 samples in `file_change` reading/hashing)**:
  - `PhpIndex::prepare`: 42.3% (6,145)
  - `AdminComponentIndexer::prepare`: 16.2% (2,352)
  - Blocked on writer channel: 9.2% (1,332)
  - `OnceLock<Option<Tree>>` preparse: 8.4% (1,215)
  - `TwigIndexer::prepare`: 4.3% (623)
  - `shopware-entityschema::SourceIndex::prepare`: 2.7% (397)
  - `RouteUsageIndexer::prepare`: 2.5% (357)
  - `RouteIndexer::prepare`: 1.7% (250)
  - `Doctrine::prepare`: 1.7% (249)
  - `CompiledCatalogIndex::prepare`: 1.1% (166)
  - `DAL::prepare`: 1.1% (162)
- **Warm `Workspace::build` (926 ms @ 1 ms)**:
  - `PhpIndex::open_project`: 672 ms (`sqlite3_step` 291 ms, `PackedIndex::build` 267 ms [91 ms winners filter, 55 ms `MemberTable::build` `driftsort`], `canonicalize` 70 ms)
  - `ServiceIndex::new` (`get_all_file_paths`): 61 ms
  - `CompiledCatalogIndex`: 31 ms
  - `AssetIndex::open_in`: 18 ms
  - Parallel restore decoder threads (`decode_rows`): ~25–30% blocked in `pthread_mutex_firstfit_lock_wait` on `Mutex<mpsc::Receiver>`.

### Criterion Benchmarks (`cargo bench -p swlsp-bench --bench parsers --bench php`)

| Benchmark | Mean Time | Throughput |
| --- | ---: | ---: |
| `JavaScript` | 385.9 µs | 126.3 MiB/s |
| `JSON` | 479.0 µs | 95.0 MiB/s |
| `PHP` | 509.6 µs | 96.6 MiB/s |
| `SCSS` | 460.7 µs | 113.0 MiB/s |
| `Twig` | 818.4 µs | 62.8 MiB/s |
| `XML` | 358.3 µs | 137.7 MiB/s |
| `XPath` | 325.3 µs | 105.6 MiB/s |
| `YAML` | 317.7 µs | 163.5 MiB/s |
| `Vue` | 561.1 µs | 74.1 MiB/s |
| `PureParsing` (`01.php`) | 11.73 µs | — |
| `SemanticBinding` (`01.php`) | 19.20 µs | — |
| `SemanticAnalysis` (`01.php`) | 14.02 µs | — |

### SQLite Cache Composition (`indexes.db`)

- **Indexed file mix**: 32,722 `.php` (162.6 MiB), 11,344 `.js` (116.8 MiB — **8,051 files / 96.05 MiB in `public/`**), 3,086 `.svg` (17.85 MiB — 2,652 in `public/`), 1,594 `.css` (12.18 MiB — 1,592 in `public/`), 1,856 `.twig` (6.79 MiB), 1,595 `.ts` (8.49 MiB).
- **Largest `indexes.db` namespaces**: `php.semantic.workspace_graphs` (32,722 rows, 52.15 MiB), `admin.usages` (70,058 rows, 23.55 MiB), `symfony.assets` (18,896 rows, 4.08 MiB), `snippets.admin` (18,700 rows, 4.03 MiB), `symfony.translations` (13,730 rows, 3.84 MiB), `workspace_symbols` (307,758 rows), `paths` (51,568 rows).

---

## 2. Memory Footprint Optimizations

### 1. Stop triple-retaining cached Symfony environments in `CompiledCatalogIndex`

- **Location**: [`crates/symfony/src/compiled_catalog_index.rs`](../crates/symfony/src/compiled_catalog_index.rs#L45-L48), [`new`](../crates/symfony/src/compiled_catalog_index.rs#L102-L122), [`Shared::publish`](../crates/symfony/src/compiled_catalog_index.rs#L221-L268)
- **Measured cost**: **64.1 MiB (30% of warm `serve` heap)** across `compiled_container_index` (50.9 MiB / 250k allocs) and `compiled_route_index` (13.2 MiB / 109k allocs).
- **Root cause**:
  1. `repository.get_all_values()` caches all 4 cached environments in `DataIndexer::cache.all` (~28.3 MiB).
  2. `CompiledCatalogIndex::new` clones all 4 `CompiledCatalogRecord`s into `Shared.records: HashMap<String, CompiledCatalogRecord>` (~25 MiB).
  3. `Shared::publish` clones the single winning record a third time into `ContainerCatalog` / `CompiledRouteCatalog` (~11 MiB).
- **Proposed fix**:
  - Store only `(path -> modified)` metadata in `Shared` (and/or persist lightweight metadata alongside or read via an uncached visitor).
  - Select the single winning path from metadata, load only that one record via an uncached path lookup (without populating `DataIndexer::cache.all`), and move its `services` / `parameters` / `globals` / `components` / `routes` directly into the catalog without cloning.
  - On update/delete, only reload from SQLite if the winning path changed or was removed.
- **Cache version bump**: None.
- **Estimated impact**: **-50 to -54 MiB permanent warm & cold RAM**, faster warm `CompiledCatalogIndex` startup.

### 2. Fix cold-index `PhpIndex` Atom leak and eager `SymbolDetail` retention

- **Location**: [`crates/php/src/lib.rs`](../crates/php/src/lib.rs#L464-L483), [`publish_graph`](../crates/php/src/lib.rs#L600-L619), [`workspace_symbols`](../crates/php/src/lib.rs#L675-L746), [`crates/php-semantic/src/packed.rs`](../crates/php-semantic/src/packed.rs), [`crates/php-semantic/src/view.rs`](../crates/php-semantic/src/view.rs)
- **Measured cost**: **+58.4 MiB extra retained cold RAM** (+32.2 MiB eager details + 26.2 MiB leaked atoms), plus **94 samples (~4.1%) on the serialized writer thread** in `after_commit` detaching details.
- **Root cause**:
  1. **Atom leak in `workspace_symbols`**: Line 684 calls `view.id()` on every class (interning 31,409 derived IDs) and line 708 calls `view.fully_qualified()` on **every** member (interning **245,164** strings like `\App\Foo::bar` into the global `Atom` arena and immediately discarding them because only containers, functions, and global constants emit `aliases`). This permanently bloats the `Atom` table from 358k (22.2 MiB) to 725k (48.4 MiB).
  2. **Eager details on cold index**: Unlike warm start (`decode_summary`), cold indexing keeps all 135,994 `SymbolDetail`s (`parameters`, `signatures`, `metadata`) alive inside `batch.pending` and `SemanticStore`, and runs `canon.detail(detail)` on the writer thread's `after_commit` callback.
- **Proposed fix**:
  - Compute `workspace_symbols` directly from `&Document` (or add non-interning view helpers) so neither `view.id()` nor member `view.fully_qualified()` interns into the global `Atom` table.
  - Immediately after `encode_workspace_graph(&graph)` in `prepare`, demote the in-memory `WorkspaceGraph` to summary/lazy form (`LazyDetails { loader }`) so `batch.pending`, `WorkspaceGraphDetacher`, and `SemanticStore` hold the same compact representation as warm restore. (Verify whether `settle` benefits from keeping details briefly or if lazy loading the small settled subset is negligible.)
- **Cache version bump**: None.
- **Estimated impact**: **-60 to -80 MiB cold retained RAM** (bringing cold steady-state in line with warm), lower peak RSS during indexing, and ~4% less writer thread work.

### 3. Drop `ParsedFile` trees and source immediately after `prepare_file`

- **Location**: [`crates/indexer/src/scanner_index.rs`](../crates/indexer/src/scanner_index.rs#L581-L608), [`crates/indexer/src/parsed_file.rs`](../crates/indexer/src/parsed_file.rs#L45-L53)
- **Measured cost**: **170.5 MiB (40%) malloc fragmentation** on cold `serve` (`Malloc Large (empty)` 62.1 MiB) and **15.7% of finisher thread time** just running `rowan::GreenNode::drop_slow`.
- **Root cause**:
  - `ParsedFile` carries `OnceLock<Option<Tree>>`, `OnceLock<LineIndex>`, and `Arc<str>` source across the worker -> writer channel (cap 2) -> writer -> finisher channel (cap 2) -> finisher (up to ~13 in-flight batches / ~650 files), solely because 6 small indexers still do not implement `PreparingIndexer`:
    - `crates/admin/src/api_request.rs`
    - `crates/feature/src/indexer.rs`
    - `crates/serializer/src/index.rs`
    - `crates/symfonyconfig/src/index.rs`
    - `crates/systemconfig/src/indexer.rs`
    - `crates/theme/src/indexer.rs`
  - Separately, [`ParsedFile::new`](../crates/indexer/src/parsed_file.rs#L47-L52) converts `String` into `Arc<str>`, which allocates and copies all 371 MiB of valid UTF-8 source instead of reusing the `String` buffer (note: once `source` is dropped immediately after `prepare_file`, `ParsedFile` doesn't even need `Arc<str>` unless shared with `Tree`).
- **Proposed fix**:
  - Implement `PreparingIndexer` on the remaining 6 indexers.
  - Drop `Tree`, `LineIndex`, and `source` inside `prepare_batch` right after `prepare_file` + `contributed_symbols` complete, passing only a lightweight `PreparedFileRef { path, extension, mutation }` to the writer.
- **Cache version bump**: None.
- **Estimated impact**: Major reduction in cold peak RSS and live fragmentation (~100–150 MiB peak/fragmentation relief); removes CST drops from the finisher thread.

### 4. Make `PackedReferences` lazy in summary `WorkspaceGraph`s

- **Location**: [`crates/php-semantic/src/codec.rs`](../crates/php-semantic/src/codec.rs#L960-L976), [`crates/php-semantic/src/codec.rs`](../crates/php-semantic/src/codec.rs#L1062-L1127), [`crates/php-semantic/src/packed.rs`](../crates/php-semantic/src/packed.rs), [`crates/php-semantic/src/resolve.rs`](../crates/php-semantic/src/resolve.rs)
- **Measured cost**: **35.7 MiB** directly in `PackedReferences` + several MiB of reference-only `Atom`s and canonicalized receiver `Type`s, plus eager parsing of every persisted type in `tables.types` at [`codec.rs:960-976`](../crates/php-semantic/src/codec.rs#L960-L976) even when only used by lazy details or references.
- **Root cause**: All 1,718,704 `PackedReferences` are decoded into RAM on startup, even though `references` is only accessed by `references_to`, `build_reverse_references`, and `materialize`.
- **Proposed fix**:
  - In codec v3, persist the 16-byte `bloom: [u64; 2]` filter in the summary header and length-prefix the `references` payload block so `decode_summary` can skip it in O(1).
  - Lazily parse `tables.types` entries in `codec.rs` (store raw `&str` slices and parse/canonicalize only the indices actually referenced by summary symbols).
  - Store `LazyReferences { bloom, loader }` on summary `PackedDocument`s; load/stream references from SQLite only for candidate documents whose `bloom` matches during `references_to` / `build_reverse_references` / `materialize`.
- **Cache version bump**: **Yes** — bump `swlsp_indexer::INDEX_VERSION` in `crates/indexer/src/version.rs` and update its test.
- **Estimated impact**: **-40 to -48 MiB permanent warm & cold RAM**, **-100 to -150 ms warm startup**.

### 5. Trim SQLite page cache retention and duplicate `get_all_file_paths` caches

- **Location**: [`crates/indexer/src/scanner.rs`](../crates/indexer/src/scanner.rs#L70-L78), [`crates/indexer/src/dataindex.rs`](../crates/indexer/src/dataindex.rs#L735-L755), [`crates/asset/src/index.rs`](../crates/asset/src/index.rs)
- **Measured cost**: **9.1 MiB** in `file_scanner.db` SQLite page cache + **~3.9 MiB** duplicated across `DataIndexer::cache.paths` and caller-owned path sets.
- **Root cause**:
  - `FILE_STATE_PRAGMAS` sets `PRAGMA cache_size=-8192` (~8–9 MiB) for `file_scanner.db` even though the comment notes file hash scans are sequential and happen once at startup.
  - Startup consumers (`AssetIndex`, `ServiceIndex`, etc.) call `get_all_file_paths()`, populating `DataIndexer::cache.paths` (`Arc<[String]>`) and cloning it into their own `HashSet<String>`.
- **Proposed fix**:
  - Lower `file_scanner.db` `cache_size` to `-512` (512 KiB) and/or run `PRAGMA shrink_memory` after `index_all` finishes.
  - Add an uncached `load_all_file_paths()` method on `DataIndexer` for one-shot startup hydration (or share the `Arc<[String]>` directly without duplicating into a second `HashSet`).
- **Cache version bump**: None.
- **Estimated impact**: **-11 to -13 MiB permanent warm & cold RAM**.

---

## 3. Parsing & CST Traversal Optimizations

### 6. Green-node fast paths for `range_trimmed_trivia` and PHP inference helpers

- **Location**: [`crates/syntax/src/tree.rs`](../crates/syntax/src/tree.rs#L162-L178), [`crates/php-inference/src/syntax.rs`](../crates/php-inference/src/syntax.rs#L84-L87), [`crates/php-inference/src/syntax.rs`](../crates/php-inference/src/syntax.rs#L307-L323)
- **Measured cost**: **524 samples (~3.6% of all worker CPU)** in `range_trimmed_trivia`, plus **175 samples (~1.2%)** in `contains_direct_yield` (91) and `has_direct_token` (84).
- **Root cause**: `range_trimmed_trivia` calls `self.preorder_with_tokens()`, which allocates red `SyntaxNode` wrappers down the subtree just to find the byte offset of the first non-trivia token. `contains_direct_yield` and `has_direct_token` likewise materialize red nodes/tokens only to inspect kinds.
- **Proposed fix**:
  - Implement `range_trimmed_trivia` by descending `self.green().children()` leftmost-first, accumulating `TextSize` across trivia tokens until the first non-trivia token — zero heap allocations.
  - Implement `has_direct_token` and `contains_direct_yield` directly on `node.green()` (`GreenNodeData::children()`).
- **Estimated impact**: **-4.5% worker CPU**, lower short-lived allocation churn during PHP indexing and live analysis.

### 7. Bounded thread-local `rowan::NodeCache`, `Tokens` reuse, and cached trivia lookup

- **Location**: [`crates/syntax/src/parse.rs`](../crates/syntax/src/parse.rs#L123-L161)
- **Measured cost**: **754 samples (~33% of parsing CPU)** inside `rowan::NodeCache` growth and recursive `node_hash` rehashing.
- **Root cause**:
  - `Parser::new` calls `GreenNodeBuilder::new()`, creating a fresh zero-capacity `NodeCache` for every file (and every embedded Vue block). Every table resize recursively rehashes all cached green nodes via `node_hash`.
  - Every `lex()` allocates a new `Tokens` buffer from scratch.
  - `eat_trivia` calls `Kind::is_trivia` on every trivia token, hitting a `OnceLock` lookup each iteration.
- **Proposed fix**:
  - Reuse a bounded thread-local `rowan::NodeCache` via `GreenNodeBuilder::with_cache`, resetting it periodically (e.g. every ~50 files or >32k interned nodes) and clearing it when a worker finishes an indexing batch so zero memory is retained when idle.
  - Reuse a thread-local `Tokens` backing buffer (`lex_into`) across parses.
  - Cache the language's trivia predicate/lookup slice directly on `Parser`.
- **Estimated impact**: Significant speedup on `swlsp-bench` parser throughput and ~2–3% cold indexing worker CPU.

### 8. SIMD `memchr` in `LineIndex` and PHP/JS lexers

- **Location**: [`crates/syntax/src/line_index.rs`](../crates/syntax/src/line_index.rs#L140-L145), [`crates/parser-php/src/lexer.rs`](../crates/parser-php/src/lexer.rs#L174-L198), [`crates/parser-js/src/lexer.rs`](../crates/parser-js/src/lexer.rs#L72-L95)
- **Root cause**:
  - `memchr_newlines` in `line_index.rs` is named after `memchr` but iterates byte-by-byte (`bytes.iter().enumerate().filter_map(...)`) instead of calling `memchr::memchr_iter(b'\n', bytes)`.
  - `index_any2` and `scan_block_comment` in the PHP and JS lexers use scalar `.iter().position()` loops instead of `memchr::memchr` / `memchr::memchr2`.
  - In `parser-php`, `leading_markup` calls `next_open_tag` even when `markup == false`.
- **Proposed fix**: Switch these loops to `memchr::memchr`, `memchr::memchr2`, and `memchr::memchr_iter`, and skip `next_open_tag` when `markup == false`.
- **Estimated impact**: Faster `LineIndex::new` across all 55k files and faster PHP/JS lexing on comment- and string-heavy files.

---

## 4. Indexing & Startup CPU Optimizations

### 9. Path-only supplemental indexing for static `public/` assets

- **Location**: [`crates/asset/src/index.rs`](../crates/asset/src/index.rs#L150-L160), [`crates/indexer/src/scanner_index.rs`](../crates/indexer/src/scanner_index.rs#L265-L325)
- **Measured cost**: **~20% of worker file-I/O time** reading/hashing **96+ MiB** of static files in `public/` (8,051 `.js`, 2,652 `.svg`, 1,592 `.css`, plus binary `.png`/`.woff2`/`.webp` assets that also trigger `String::from_utf8_lossy`).
- **Root cause**: For static files under `public/`, `AssetIndex` only records the path (`Kind::PublicFile`) and never inspects content (except for `manifest.json` / `entrypoints.json`). Yet `FileScanner` reads every file into memory, computes xxh3, runs UTF-8 validation/lossy conversion, and ships it through `ParsedFile`.
- **Proposed fix**:
  - Support a path-only supplemental indexer capability (or detect when only path-only indexers claim a file inside an otherwise skipped directory like `public/`).
  - For path-only files, skip reading file contents, xxh3 hashing, and `ParsedFile` source allocation; track existence / `(size, mtime)` in `file_scanner.db`.
- **Cache version bump**: None (or minor state handling in `file_scanner.db` if hash column is left empty/sentinel for path-only entries).
- **Estimated impact**: Eliminates ~100 MiB of disk I/O + UTF-8 decoding + allocations during cold index and avoids re-reading static assets on touched-mtime runs.

### 10. Optimize `PackedIndex::build` and parallel restore `decode_rows`

- **Location**: [`crates/php-semantic/src/snapshot.rs`](../crates/php-semantic/src/snapshot.rs#L366-L426), [`MemberTable::build`](../crates/php-semantic/src/snapshot.rs#L562-L605), [`crates/php-semantic/src/store.rs`](../crates/php-semantic/src/store.rs#L392-L430)
- **Measured cost**: **10.5% of cold wall time** (376 samples across `end_indexing_batch` + `settle`) and **267 ms (29% of warm `Workspace::build`)**, plus **25–30% mutex wait** in parallel restore threads.
- **Root cause**:
  1. **Winners pass (34% of `PackedIndex::build`)**: Lines 415–426 re-iterate all 279k symbols and call `index.find_ref(*reference)` (re-computing symbol ID hashes and probing the hash table) solely to filter winning declarations in document order.
  2. **`MemberTable::build` (21% of `PackedIndex::build`)**: Lines 562–567 run a global `driftsort` across all 245k `SymRef`s, invoking `Atom::as_str()` (2 atomic `Acquire` loads + varint decode) and `cmp_lower` on every comparison (~4.5M comparisons).
  3. **`decode_rows` contention**: 4 decoder threads contend on a single `Mutex<mpsc::Receiver<Vec<Vec<u8>>>>` held across `recv()`.
- **Proposed fix**:
  - Maintain a flat `Vec<bool>` (or bitset) indexed by `(doc_offset + symbol_index)` during the first `index.symbols` insert loop: mark the inserted symbol `true` and clear any replaced `existing` symbol to `false`. Build `winners` in one linear scan with zero hash lookups.
  - In `MemberTable::build`, bucket members by `container` first (e.g. a map/table from `container: Atom` -> small `Vec<SymRef>` or radix-style counting pass), then sort each small per-container slice (caching or comparing member name bytes directly).
  - Replace `Mutex<mpsc::Receiver>` in `decode_rows` with a lock-free/MPMC queue (e.g. `crossbeam_channel` if already in workspace, or round-robin per-worker `sync_channel`s / atomic work-stealing index over chunked buffers).
- **Cache version bump**: None.
- **Estimated impact**: **-120 to -160 ms warm startup** and **-5 to -7% cold wall time**.

### 11. Single-pass JS extraction and batched writes in `AdminComponentIndexer`

- **Location**: [`crates/admin/src/usage_javascript.rs`](../crates/admin/src/usage_javascript.rs), [`crates/admin/src/indexer.rs`](../crates/admin/src/indexer.rs)
- **Measured cost**: **16.2% of all worker CPU** (2,352 samples; 917 in `parse_admin_javascript_usages` including 132 in `compact_node_expression` -> `text_string`) and **25.5% of writer `index_file` CPU**.
- **Root cause**:
  - For every `JS_STRING` literal, `parse_admin_javascript_usages` runs up to 12 separate ancestor walks (`call_at`, `property_at`, `string_in_call`) and repeatedly allocates `text_string()` copies.
  - `prepare_writes` walks the entire JS CST ~10 separate times across usages, registrations, mixins/modules, runtime registries, wrapped components, and definitions.
  - `index_prepared` executes 12–16 `batch_save_items_in` calls per Admin JS/TS/Vue file (clearing `mixin_index` and `module_index` twice and writing to empty repositories on cold index).
- **Proposed fix**:
  - Walk each JS CST once (or collect calls/properties/strings in one pass), compute each string's enclosing call/property once, and slice `&source[range]` instead of calling `text_string()`.
  - Deduplicate `mixin_index` / `module_index` clears and skip empty repository writes when a path is newly inserted.
- **Cache version bump**: None.
- **Estimated impact**: **-8 to -10% total worker CPU** and **~10–15% writer CPU**.

### 12. Skip dead per-PHP-file work and tighten prefilters across indexers

- **Locations & measured costs**:
  1. **PHP indexing mode** ([`crates/php/src/semantic_api.rs`](../crates/php/src/semantic_api.rs), [`crates/php-inference/src/analyzer.rs`](../crates/php-inference/src/analyzer.rs#L91-L155)): During workspace indexing, `WorkspaceGraph` discards `document.issues` and variable references, yet `Analyzer::run` parses PHPDoc suppressions (`swlsp_php_suppression::parse`, 143 samples), runs `validate_declarations` (override/final/abstract checks), and executes `relink_variable_references`. Add an indexing mode that skips validation, suppression parsing, and variable relinking while keeping all symbol/return/reference inference identical.
  2. **`Scope::imports` cloning in `php-binder`** ([`crates/php-binder/src/builder.rs`](../crates/php-binder/src/builder.rs#L99-L113)): Clones `HashMap<Str, Str>` import tables into every scope (method/closure/block) of a file. Wrap `ImportTable` (or its maps) in `Arc` so scopes share immutable tables with zero cloning.
  3. **`shopware-entityschema::SourceIndex`** ([`crates/shopware-entityschema/src/source_index.rs`](../crates/shopware-entityschema/src/source_index.rs#L48-L114), **397 samples = 2.7% worker CPU**): Walks all 32,722 PHP files with no text prefilter, calls `class.text_string().contains("ENTITY_NAME")` allocating ~150 MiB of full class source strings, and calls `batch_save_items_in` with empty items on ~31,500 non-matching files. Add a fast `FoldAsciiMatcher` prefilter on `file.source()` for `EntityDefinition`/`EntityExtension`/`ENTITY_NAME`/the 8 method names, and slice `&source[class.text_range()]` instead of `class.text_string()`.
  4. **`doctrine::Index` candidate matcher** ([`crates/doctrine/src/candidate.rs`](../crates/doctrine/src/candidate.rs#L78-L91), **249 samples = 1.7% worker CPU**): Runs a byte-by-byte scalar Aho-Corasick loop over all 162 MiB of PHP with no early exit. Replace with SIMD `FoldAsciiMatcher` / `memchr` or add early exit when all required flags are set.
  5. **`php::twig_context`** ([`crates/php/src/twig_context.rs`](../crates/php/src/twig_context.rs#L23-L24), **235 samples**): Prefilter `["render", "template", "stream"]` false-matches `@template` PHPDocs and `StreamInterface`, triggering 2 CST walks on thousands of non-rendering files. Narrow the prefilter (e.g. `render`, `stream`, `#[Template`, `@Template`, `.twig`) or combine the two `query::visit` passes into one.
  6. **`twig::TwigIndexer`** ([`crates/twig/src/indexer.rs`](../crates/twig/src/indexer.rs#L558-L561), **180+ samples**): Calls `php_template_references_uncached` on all 32,722 PHP files without a `.twig` / template prefilter, allocates `text_string()` in `php_string_is_static`, and issues 7+ empty `save()` calls per PHP file on the writer thread. Add a `.twig` / `@` prefilter and skip empty saves for newly indexed paths.
- **Cache version bump**: None.
- **Estimated impact**: **-10 to -15% total worker CPU** and substantial writer SQLite relief.

### 13. SQLite query, writer, and file-discovery hot paths

- **Locations**:
  - [`crates/indexer/src/dataindex.rs`](../crates/indexer/src/dataindex.rs#L741-L755) (`get_all_file_paths_view`)
  - [`crates/indexer/src/dataindex.rs`](../crates/indexer/src/dataindex.rs#L360-L408) (`save_in`, `register_namespace`)
  - [`crates/admin/src/indexer.rs`](../crates/admin/src/indexer.rs#L952-L977) (`is_meteor_declaration_path`)
  - [`crates/indexer/src/paths.rs`](../crates/indexer/src/paths.rs#L107-L135) (`relative_path_within`)
  - [`crates/indexer/src/scanner.rs`](../crates/indexer/src/scanner.rs#L643-L678) (`discover_files`)
- **Measured cost**: ~150 ms of warm startup in `get_all_file_paths_view`, writer SQLite churn in `save_in` + 131 samples in `with_encoded`, and discovery CPU allocations.
- **Root causes & fixes**:
  1. **`get_all_file_paths_view` query plan**: Currently runs `SELECT p.path FROM paths p WHERE EXISTS (SELECT 1 FROM data d WHERE d.namespace = ? AND d.path_id = p.id) ORDER BY p.path`, scanning all 51,568 `paths` rows per namespace. Rewrite to:
     ```sql
     SELECT p.path
     FROM (SELECT DISTINCT path_id FROM data WHERE namespace = ?) d
     JOIN paths p ON p.id = d.path_id
     ORDER BY p.path
     ```
     so SQLite uses the covering `(namespace, path_id)` index directly.
  2. **Per-call `register_namespace` & redundant `DELETE` on new paths**:
     - Cache registered namespace IDs per `Store` so `INSERT OR IGNORE INTO namespaces` runs once per namespace instead of once per file × indexer.
     - Have `connection.path_id(path)` report whether the `path_id` was freshly inserted in the database (`(i64, bool)`): when a path is brand new (the entire cold index!), skip `DELETE FROM data WHERE namespace = ? AND path_id = ?` and skip empty item lists altogether without touching `paths` or `data`.
     - Optionally encode MessagePack + LZ4 blobs (`with_encoded`, 131 writer samples) during `prepare` for large indexers to offload compression from the single writer thread.
  3. **Discovery path allocations**:
     - Short-circuit `is_meteor_declaration_path` on `file_path.ends_with(".d.ts")` before cleaning and allocating strings.
     - Optimize `relative_path_within` to avoid 3× `String` allocations on already-clean slash paths (`Cow<'_, str>`).
     - Collect discovered file paths in per-thread `Vec<String>` buffers inside `walker.run` and merge once per thread instead of locking `Mutex<Vec<String>>` per file.
- **Cache version bump**: None.
- **Estimated impact**: **-100 to -150 ms warm startup**, faster discovery, and measurably less serialized SQLite writer work on cold index.

---

## 5. Suggested Implementation Waves

| Wave | Items | Cache Version Bump? | Expected Combined Impact |
| --- | --- | :---: | --- |
| **Wave 1 — Quick, high-ROI memory & startup wins** *(Completed)* | #1 (`CompiledCatalogIndex`), #2 (cold `PhpIndex` atom leak + lazy details), #5 (`file_scanner.db` cache + uncached paths), #10 (`PackedIndex::build` + `decode_rows`), #13 (`DataIndexer` SQL/writes + discovery) | No | Warm RAM **-60 to -67 MiB**; Cold retained RAM **-120 to -145 MiB**; Warm startup **-250 to -350 ms**; Cold time **-10 to -15%** |
| **Wave 2 — Cold peak memory, parsing & worker CPU** *(Completed)* | #3 (6 `PreparingIndexer`s + drop `ParsedFile` early), #6–#8 (`range_trimmed_trivia` green walk, bounded `NodeCache` + `Tokens` reuse, `memchr`), #11 (`AdminComponentIndexer`), #12 (PHP indexing mode + prefilters) | No | Cold fragmentation **-100+ MiB**; Cold wall time **-25 to -35%**; Higher parser throughput across `swlsp-bench` |
| **Wave 3 — Deeper architectural wins** *(Completed)* | #4 (lazy `PackedReferences` codec v3 + adaptive Bloom + batched reference streaming), #9 (path-only supplemental `public/` assets) | Yes (`INDEX_VERSION` 207 → 208) | Additional **-40 to -48 MiB** warm & cold RAM; **-100 to -150 ms** warm startup; **-100 MiB** static asset I/O |
| **Wave 4 — Writer pipeline, compact semantic/admin storage, and prepare CPU** *(Completed)* | Compact `PackedHierarchy` (32 B) & `PackedDocument` (144 B / 160 B `Arc`), 32-bit `SymRef` + compact `MemberTable::groups`, compact `admin.usages` + worker-side pre-encoding, `PRAGMA temp_store=MEMORY` + `GROUP_COMMIT_MUTATIONS=32` + `WRITER_QUEUE_BATCHES=4`, `AdminComponentIndexer::prepare` & green-tree/single-pass Vue optimizations, parallel PHAR extraction, compact `swlsp-syntax` kind tables, hashed tracked paths, startup codec buffer cleanup | Yes (`INDEX_VERSION` 208 → 209) | Additional **-14 to -18 MiB** warm/cold live heap; **-42 MiB** cold `serve` footprint; **-25 MiB** `indexes.db`; **-0.5 to -1.1 s** cold index |

### Wave 1 Measured Results (`~/Developer/sw-trunk`, alternating vs `467cffe`)

| Metric | Baseline (`467cffe`) | Wave 1 | Delta |
| --- | ---: | ---: | ---: |
| **Warm `index` wall time** | 1.20–1.23 s | **0.83–0.86 s** | **-31% (-370 ms)** |
| **Warm `index` peak footprint / RSS** | 286.0 / 303.7 MiB | **251.1–255.2 / 268.8–272.9 MiB** | **-31 to -35 MiB** |
| **Cold `index` wall time (indexing / ready)** | 6.47–7.32 s / 7.11–8.11 s | **6.25 s / 6.85–6.88 s** | **-0.25 to -1.25 s** |
| **Cold `index` peak footprint / RSS** | 412–419 / 576–596 MiB | **365–382 / 536–557 MiB** | **-37 to -47 MiB** |
| **Warm `serve` `initialize` latency** | 0.690 s | **0.382 s** | **-45% (-308 ms)** |
| **Warm `serve` idle live heap / allocs** | 203.7 MiB / 830k | **136.6 MiB / 502k** | **-67.1 MiB (-33%) / -40% allocs** |
| **Warm `serve` resident / phys footprint** | 260.5 / 284.0 MiB | **215.1 / 259.4 MiB** | **-45.4 / -24.6 MiB** |
| **Cold `serve` idle live heap / allocs** | 260.1 MiB / 1.16M | **161.1 MiB / 531k** | **-99.0 MiB (-38%) / -54% allocs** |
| **Cold `serve` resident / phys footprint** | 497.6 / 418.4 MiB | **432.5 / 370.2 MiB** | **-65.1 / -48.2 MiB** |
| **Cold `PhpIndex` `details` / `lazy_details`** | 139,644 / 0 | **3,650 / 136,000** | Matches warm start |
| **Cold `PhpIndex` graph / atom table** | 108.6 / 48.4 MiB (725k atoms) | **76.5 / 32.4 MiB (474k atoms)** | **-48.1 MiB (-251k atoms)** |
| **Warm `lsp_bench.py` (1,935 reqs, 45 files)** | 14,512 ms | **13,816 ms** | **-5% (-696 ms), 0 mismatches** |
| **Cold `lsp_bench.py` (1,935 reqs, 45 files)** | 12,736 ms | **12,945 ms** | **0 mismatches** |

Additional fixes landed during Wave 1 validation:
- Started the filesystem watcher before sending `shopware/indexingCompleted` in `crates/lsp/src/workspace.rs` (closing a race exposed by faster startup/diagnostics).
- Switched `bundle_catalog` (`crates/symfony/src/route_resource_resolver.rs`) and `console::helpers` (`crates/console/src/helper.rs`) from `global_symbols()` to resident `global_class_views()`, and split `ClassCatalog` (`crates/php/src/semantic_api.rs`) so `class_names_view()` does not materialize all 31k classes from SQLite.

### Wave 2 Measured Results (`~/Developer/sw-trunk`, alternating vs Wave 1 `98bfaa9`)

| Metric | Wave 1 (`98bfaa9`) | Wave 2 | Delta vs Wave 1 (vs `467cffe`) |
| --- | ---: | ---: | --- |
| **Cold `index` wall time (indexing / ready)** | 5.89–6.77 s / 6.5–7.5 s | **5.29–5.31 s / 5.9–6.0 s** | **-10% to -22%** (**-31% indexing vs `467cffe`**) |
| **Cold `index` user CPU** | 36.70–37.07 s | **29.61–29.77 s** | **-19.6% (-7.2 s CPU)** |
| **Cold `index` peak footprint / RSS** | 370.0–382.9 / 528–545 MiB | **368.0–373.3 / 531–548 MiB** | -2 to -10 MiB footprint (**-45 MiB vs `467cffe`**) |
| **Warm `index` wall time (ready)** | 0.80–0.82 s (436–455 ms) | **0.80–0.81 s (431–440 ms)** | Stable (**-34% vs `467cffe`**) |
| **Cold `serve` ready / phys footprint** | 6.723 s / 374.3 MiB | **6.272 s / 355.8–364.6 MiB** | **-451 ms / -10 to -19 MiB** |
| **Warm `serve` init / ready / phys footprint** | 0.386 s / 0.850 s / 205.2 MiB | **0.362 s / 0.805 s / 196.7 MiB** | **-24 ms / -45 ms / -8.5 MiB** |
| **Cold `PhpIndex` graph / atom table** | 76.5 / 32.4 MiB (474k atoms) | **76.5 / 31.3 MiB (459k atoms)** | **-1.1 MiB (-15k atoms)** |
| **Cold `lsp_bench.py` (1,935 reqs, 45 files)** | 12,149 ms (7.4 s index) | **12,267 ms (6.8 s index)** | **-0.6 s index, 0 mismatches** |
| **Warm `lsp_bench.py` (1,935 reqs, 45 files)** | 13,327 ms | **13,241 ms** | **-86 ms (-1%), 0 mismatches** |
| **SQLite index parity (all 67 namespaces)** | 307,793 ws symbols / 51,573 paths | **307,793 / 51,573** | **100% bit-for-bit identical** (non-phar rows) |

Criterion parser & PHP microbenchmarks (`cargo bench --locked -p swlsp-bench --bench parsers --bench php`):

| Benchmark | Baseline (`467cffe`) | Wave 2 | Delta |
| --- | ---: | ---: | ---: |
| `JavaScript` | 385.9 µs (126.3 MiB/s) | **340.8 µs (143.0 MiB/s)** | **-11.7%** |
| `JSON` | 479.0 µs (95.0 MiB/s) | **460.5 µs (98.8 MiB/s)** | **-3.9%** |
| `PHP` | 509.6 µs (96.6 MiB/s) | **496.6–501.8 µs (98–99 MiB/s)** | **-2.0% to -2.6%** |
| `SCSS` | 460.7 µs (113.0 MiB/s) | **436.9 µs (119.2 MiB/s)** | **-5.2%** |
| `Twig` | 818.4 µs (62.8 MiB/s) | **768.2 µs (66.9 MiB/s)** | **-6.1%** |
| `XML` | 358.3 µs (137.7 MiB/s) | **343.5 µs (143.7 MiB/s)** | **-4.1%** |
| `XPath` | 325.3 µs (105.6 MiB/s) | **312.9 µs (109.8 MiB/s)** | **-3.8%** |
| `YAML` | 317.7 µs (163.5 MiB/s) | **278.8 µs (186.3 MiB/s)** | **-12.2%** |
| `Vue` | 561.1 µs (74.1 MiB/s) | **494.2 µs (84.1 MiB/s)** | **-11.9%** |
| `PureParsing` (`01.php`) | 11.73 µs | **8.75 µs** | **-25.9%** |
| `SemanticBinding` (`01.php`) | 19.20 µs | **18.76 µs** | **-2.3%** |
| `SemanticAnalysis` (`01.php`) | 14.02 µs | **11.99 µs** | **-14.4%** |

Note on cold `serve` fragmentation on macOS ARM64: even after dropping `ParsedFile` trees and source immediately after `prepare_file`, macOS `xzone_malloc` retains ~211 MiB of fragmentation after a cold bulk index (`Malloc Small`: 357 MiB dirty for 161 MiB live due to long-lived `PackedDocument` objects interleaving on worker threads with short-lived parsing/analysis allocations in the same 16 KiB pages, plus 72 MiB in `Malloc Large (empty)` deferred reclaim). Linux builds already use `mimalloc` (`crates/cli/src/main.rs`). Further cold-and-warm steady-state memory reduction comes from Wave 3 (#4 lazy `PackedReferences` and #9 path-only supplemental `public/` assets).

### Wave 3 Measured Results (`~/Developer/sw-trunk`, alternating vs Wave 2 `91803e1`)

| Metric | Wave 2 (`91803e1`) | Wave 3 | Delta vs Wave 2 |
| --- | ---: | ---: | --- |
| **Cold `index` wall time (indexing / ready)** | 6.21–6.28 s (5.34–5.40 s / 5.9–6.0 s) | **6.06 s (5.18 s / 5.8 s)** | **-3% wall / -10% sys CPU** (`6.19 → 5.59 s`) |
| **Cold `index` peak footprint / RSS** | 368.0–375.1 / 537.2–538.7 MiB | **333.0–337.5 / 479.5–481.6 MiB** | **-36 MiB footprint / -57 MiB RSS** |
| **Cold `index` skipped oversized files** | 21 | **0** | Static `public/` bundles indexed path-only |
| **Warm `index` wall time** | 0.80–0.81 s | **0.68–0.69 s** | **-15% (-120 ms)** |
| **Warm `index` peak footprint / RSS** | 258.1–262.0 / 277.0–280.9 MiB | **153.7–155.3 / 186.0–193.7 MiB** | **-105 MiB (-40%) footprint / -89 MiB RSS** |
| **Cold `serve` ready / phys footprint** | 6.839 s / 359.9 MiB | **6.051 s / 317.4 MiB** | **-788 ms / -42.5 MiB** |
| **Cold `serve` idle live heap / allocs** | 161.0 MiB / 536k | **110.5 MiB / 366k** | **-50.5 MiB (-31%) / -32% allocs** |
| **Warm `serve` init / ready** | 0.399 s / 0.802 s | **0.252 s / 0.664 s** | **-37% init / -17% ready** |
| **Warm `serve` phys footprint** | 271.5 MiB | **120.7 MiB** | **-150.8 MiB** |
| **Warm `serve` idle live heap / allocs** | 140.8 MiB / 507k | **88.9 MiB / 339k** | **-51.9 MiB (-37%) / -33% allocs** |
| **Cold `PhpIndex` `references` / `lazy_references`** | 1,718,851 / 0 | **1,718,851 / 1,718,851** | `reference_strings/types/values = 0` |
| **Cold `PhpIndex` graph / atom table** | 76.5 / 31.3 MiB (459k atoms) | **43.1 / 26.2 MiB (382k atoms)** | **-38.5 MiB (-77k atoms)** |
| **Cold `lsp_bench.py` (1,935 reqs, 45 files)** | 12,668 ms (`php refs: 580 ms`) | **12,759 ms (`php refs: 559 ms`)** | **0.96x `php refs`, 0 mismatches** |
| **Warm `lsp_bench.py` (1,935 reqs, 45 files)** | 13,738 ms (`php refs: 1,263 ms`) | **13,117 ms (`php refs: 1,232 ms`)** | **-5% (-621 ms), 0.98x `php refs`, 0 mismatches** |
| **SQLite index parity (all 67 namespaces)** | 307,793 ws symbols | **307,793 ws symbols** | 65/67 identical; `symfony.assets` +21 (previously skipped >8 MiB bundles); `shopware.dal.criteria_members` -333 (stopped parsing compiled `public/` JS bundles) |

Key design finding during Wave 3 benchmarking: a fixed 512-bit (`[u64; 8]`) Bloom filter saturated on the ~1,000 largest PHP files (>200 unique reference strings), adding a ~22–25 ms floor to rare-symbol `textDocument/references` queries. Switching `ReferenceBloom` to an adaptive power-of-two bitset (`Small([u64; 8])` inline for ≤48 unique strings, `Large(Box<[u64]>)` growing in powers of two up to 512 words to keep fill ≤ ~35%) cost only +1.5 MiB of live heap while making streamed `php references` and `migration references` slightly faster than Wave 2's in-memory scan.

### Wave 4 Measured Results (`~/Developer/sw-trunk`, alternating vs Wave 3 `a0a933f`)

| Metric | Wave 3 (`a0a933f`) | Wave 4 | Delta vs Wave 3 |
| --- | ---: | ---: | --- |
| **Cold `index` wall time (indexing / ready)** | 6.05–7.60 s (5.14–6.63 s / 5.77–7.28 s) | **5.52–6.45 s (4.82–4.86 s / 5.25–5.30 s)** | **-9% to -15% wall / -0.3 to -1.8 s indexing** |
| **Cold `index` peak footprint / RSS** | 296.4–300.0 / 461.3–463.6 MiB | **261.2–270.1 / 419.4–430.3 MiB** | **-30 to -35 MiB footprint / -33 to -42 MiB RSS** |
| **Warm `index` wall time / RSS** | 0.69–0.70 s / 187.9–200.3 MiB | **0.68–0.69 s / 175.0–178.0 MiB** | **-13 to -22 MiB RSS** |
| **Cold `serve` ready / phys footprint** | 5.965 s / 288.1 MiB | **5.437 s / 246.4 MiB** | **-528 ms (-9%) / -41.7 MiB** |
| **Cold `serve` idle live heap / allocs** | 110.0 MiB / 365k | **95.7 MiB / 329k** | **-14.3 MiB (-13%) / -36k allocs** |
| **Warm `serve` init / peak phys footprint** | 0.267 s / 173.9 MiB | **0.247 s / 157.7 MiB** | **-20 ms init / -16.2 MiB peak** |
| **Warm `serve` idle live heap / allocs** | 89.0 MiB / 339k | **71.1 MiB / 302k** | **-17.9 MiB (-20%) / -37k allocs** |
| **Cold `PhpIndex` `estimated_graph_bytes`** | 43.1 MiB | **36.9 MiB** | **-6.2 MiB (-14%)** |
| **`shopware_trunk_indexing_profile` total time** | 8.73 s | **6.96 s** | **-20% (-1.77 s)** |
| **On-disk `indexes.db` / `admin.usages`** | 287.09 MiB / 23.56 MiB | **262.34 MiB / 0.87 MiB** | **-24.75 MiB (`admin.usages` 27× smaller)** |
| **SQLite index parity (all 67 namespaces)** | 307,775 ws symbols / 70,069 admin usages | **307,775 / 70,069** | **0 row count diffs across all 67 namespaces** |
| **`lsp_bench.py` (7,477 reqs)** | 43,817 ms (`index: 6.8 s`) | **43,156 ms (`index: 6.5 s`)** | **-2% total, 0 of 7,477 mismatches** |

Note on macOS allocator A/B test during Wave 4: enabling `mimalloc` on macOS (already used on Linux in `crates/cli/src/main.rs`) sped up cold indexing by ~1.0 s (-15% user CPU) but regressed macOS peak footprint by +110 MiB (`315 → 426 MiB`) and idle warm `serve` physical footprint by +66 MiB (`125 → 191 MiB`) due to per-thread segment retention, so macOS was kept on the system allocator.

### Cumulative Impact (`467cffe` → Wave 4 on `~/Developer/sw-trunk`)

| Metric | Baseline (`467cffe`) | Wave 4 | Total Delta |
| --- | ---: | ---: | --- |
| **Cold `index` wall time (indexing)** | 10.10 s (7.63 s) | **5.52 s (4.82 s)** | **-45% wall (-37% indexing)** |
| **Cold `index` peak footprint / RSS** | 418.1 / 586.1 MiB | **261–270 / 419–430 MiB** | **-153 MiB (-37%) footprint / -160 MiB RSS** |
| **Warm `index` wall time** | 1.25 s | **0.68–0.69 s** | **-45% (-565 ms)** |
| **Warm `index` peak footprint / RSS** | 300.2 / 318.0 MiB | **157–160 / 175–178 MiB** | **-142 MiB (-47%) footprint / -141 MiB RSS** |
| **Cold `serve` ready** | 8.33 s | **5.44 s** | **-35% (-2.89 s)** |
| **Cold `serve` idle live heap / allocs** | 265.8 MiB / 1.16M | **95.7 MiB / 329k** | **-170.1 MiB (-64%) / -72% allocs** |
| **Cold `serve` phys footprint** | 410.2–418.4 MiB | **246.4 MiB** | **-164 to -172 MiB (-40%)** |
| **Warm `serve` `initialize` / ready** | 0.690 s / 1.12 s | **0.247 s / 0.679 s** | **-64% init / -39% ready** |
| **Warm `serve` idle live heap / allocs** | 200.2–203.7 MiB / 830k | **71.1 MiB / 302k** | **-129 to -133 MiB (-65%) / -64% allocs** |
| **Cold `PhpIndex` graph / atom table** | 108.6 / 48.4 MiB (725k atoms) | **36.9 / 26.2 MiB (382k atoms)** | **-93.9 MiB (-60%) / -343k atoms** |
| **On-disk `indexes.db`** | 288 MiB | **262.3 MiB** | **-25.7 MiB (-9%)** |

---

## 6. Validation & Benchmarking Protocol

For each wave:

1. **Correctness**:
   - Targeted crate tests while iterating (`cargo test -p swlsp-...`).
   - Full backend check: `make rust-check`.
   - End-to-end behavioral parity check on `~/Developer/sw-trunk` using `scripts/bench/lsp_bench.py` and `scripts/bench/compare.py` (confirming 0 unintended response diffs between baseline and optimized builds).
2. **Performance & Memory** (alternating baseline vs candidate runs, isolated `SHOPWARE_LSP_CACHE_DIR`):
   - Cold & warm CLI index via `/usr/bin/time -l ./target/release/shopware-lsp -v index --root ~/Developer/sw-trunk`.
   - Idle cold & warm `serve` footprint via `vmmap -summary` and `heap -s`.
   - Semantic storage audit via:
     ```bash
     SHOPWARE_LSP_PROFILE_SEMANTIC_STORAGE=1 \
     SHOPWARE_LSP_REAL_WORLD_ROOT=~/Developer/sw-trunk \
       cargo test --release -p swlsp-app --features integration --lib \
       -- --exact tests::real_world::index_profile::shopware_trunk_indexing_profile --nocapture
     ```
   - Parser & PHP microbenchmarks via `cargo bench -p swlsp-bench --bench parsers --bench php`.
