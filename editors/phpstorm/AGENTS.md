# PhpStorm plugin

The repository-wide contributor guide applies. This directory contains the
Kotlin client for PhpStorm and IntelliJ IDEA Ultimate; analysis stays in the
shared Rust server under `crates/`.

- Keep the plugin a process and UI adapter. Do not add a native index,
  inspection, or completion or navigation provider. The contract is
  `docs/phpstorm-integration.md` in the repository root.
- Keep `ShopwareProjectDetection` and the marker list in `ShopwareProjectRoots`
  in step with the pinned server, not with this checkout. When
  `crates/projectdetect` changes, update them together with the pin.
- `gradle/shopware-lsp.properties` pins the released server bundled during
  local development and pull requests. Tagged releases in
  `.github/workflows/release.yml` automatically bundle that tag's freshly built
  VSIX archives and publish `<tag>-eap` to the JetBrains Marketplace `eap`
  channel. Follow `doc/lsp-integration.md` when updating the local pin.
- Keep the plugin ID `de.shyim.shopware6`; Marketplace updates depend on it.
- Record user-visible changes under `Unreleased` in `CHANGELOG.md`.

From the repository root, run `mise run phpstorm-check`,
`mise run phpstorm-build`, and `mise run phpstorm-contracts`. The first two need
a JDK (17 or newer) to start Gradle, which downloads JDK 25 and the IDE. The
contract task needs neither: it builds the local server and checks the requests
the plugin sends.
