# Installation

> [!WARNING]
> Shopware Language Server is experimental. Features and editor integrations
> may change, and you may encounter bugs or incomplete results.

Choose your editor below. After opening a Shopware or Symfony project, allow
its initial workspace index to complete before trying completion and navigation.

## PhpStorm

The experimental LSP integration is available through the Shopware plugin's
EAP channel. You must add its custom plugin repository manually:

1. Open **Settings → Plugins** in PhpStorm.
2. Click the gear icon and select **Manage Plugin Repositories**.
3. Add the following repository URL:

   ```text
   https://plugins.jetbrains.com/plugins/eap/17632
   ```

4. Apply the repository settings, then install or update the **Shopware**
   plugin from the Plugins page.
5. Restart PhpStorm if prompted and open your Shopware project.

With the EAP plugin installed, Shopware-specific IntelliSense/autocomplete is
powered by the LSP server. PhpStorm continues to provide its native language
support; the LSP adds framework-aware intelligence.

This is an experimental preview channel, not the stable plugin channel. The
[PhpStorm integration guide](phpstorm-integration.md) describes the technical
contract for editor integrators; it is not required for installation.

## VS Code

Shopware Language Server requires VS Code 1.101 or newer and the extension's
**pre-release version**, not the stable release.

1. Open **Shopware Language Server** on the
   [Visual Studio Marketplace](https://marketplace.visualstudio.com/items?itemName=shopware.shopware-lsp)
   in VS Code.
2. Select **Install Pre-Release Version**. If the extension is already installed,
   select **Switch to Pre-Release Version** on its extension page.
3. Open a Shopware or Symfony workspace folder.
4. Start editing. The platform-specific extension package includes the server
   executable and starts it automatically for supported projects.

VSCodium and other Open VSX clients can install the pre-release version from
[Open VSX](https://open-vsx.org/extension/shopware/shopware-lsp).
If your client cannot select a pre-release, install a preview VSIX as described
below.

The default activation mode is conservative. The extension starts only when it
recognizes Shopware Composer metadata, a Shopware app manifest, Symfony's
`config/bundles.php`, or an explicit `.config/shopware-lsp.yaml` file. It does
not index unrelated PHP projects.

### Preview builds

The pre-release version is required for the experimental LSP. As an alternative
to selecting it in your editor's extension marketplace, install a preview VSIX
manually:

Odd-minor tags (for example `0.3.0`) run the
[Release workflow](https://github.com/shopware/shopware-lsp/actions/workflows/release.yml)
on its pre-release channel, which builds platform-specific pre-release VSIX packages for macOS, Linux,
Alpine, and Windows and attaches them to a GitHub pre-release. The marketplaces
only accept numeric `major.minor.patch` versions, so the extension follows the
VS Code convention: odd minors are pre-releases, even minors are stable.

1. Open the latest pre-release on
   [GitHub Releases](https://github.com/shopware/shopware-lsp/releases).
2. Download the VSIX for your operating system and architecture.
3. Run **Extensions: Install from VSIX...** in VS Code.

After approval through the gated `preview` deployment environment, pre-release
packages are also published to the pre-release channel of the Marketplace and
Open VSX. A stable release channel does not mean the experimental language
server is production-ready.

## Zed

The [Zed extension](../editors/zed/README.md) provides language-server support,
MCP tools for the Agent Panel, snippets, and optional generator tasks. Install
it as a development extension by selecting `editors/zed` in Zed's **Install
Dev Extension** action. Rust via rustup is required to compile the extension;
the server binary is downloaded automatically.

## Other editors and standalone use

Put `shopware-lsp` on your `PATH` and configure your editor to start it over
stdin/stdout. Running it without a subcommand starts the language server.

### npm

With Node.js 22 or newer, try the preview once or install it globally.

```bash
npx @shopware-ag/shopware-lsp@prerelease version
npm install --global @shopware-ag/shopware-lsp@prerelease
shopware-lsp version
```

Keep the `@prerelease` tag until the first stable npm release. The installer
downloads the matching archive from GitHub Releases and checks its SHA-256
digest. Allow the package's install script and access to GitHub.
The npm package supports macOS and glibc Linux on
x64 and arm64, and Windows on x64. For Alpine or ARMv7, use an archive below.

### Native archives and Homebrew

Download the matching zip from
[GitHub Releases](https://github.com/shopware/shopware-lsp/releases).
Archives (`shopware-lsp_<version>_<os>_<arch>.zip`) exist for macOS
(amd64, arm64), Linux (amd64, arm64, arm) and Windows (amd64), with
`checksums.txt` alongside. The Linux archives need glibc 2.17 or newer; on
Alpine or other musl systems use the fully static `*_musl` archives. On macOS
and Linux, `brew install --cask shopware/tap/shopware-lsp` installs the
release binary.

The native server is a self-contained Rust executable. It runs without Node.js,
PHP or system SQLite.

### Building from source

Install Rust with [rustup](https://rustup.rs) (the repository's
`rust-toolchain.toml` selects the pinned version) and a C compiler, then run:

```bash
git clone https://github.com/shopware/shopware-lsp.git
cd shopware-lsp
cargo build --locked --release -p swlsp-cli
./target/release/shopware-lsp version
```

Set `SHOPWARE_LSP_VERSION=<version>` during the build to embed a version
string; otherwise the binary reports `dev`. The VS Code extension finds a
development build at `target/release/shopware-lsp` automatically when it runs
from `editors/vscode` in this repository.

See [custom commands](custom-commands.md) for custom protocol commands and a
Neovim example.
