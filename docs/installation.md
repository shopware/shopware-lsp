# Installation

> [!WARNING]
> Shopware Language Server is experimental. Features may change, and you may find bugs
> or incomplete results.

Pick your editor:

- [VS Code](#vs-code)
- [PhpStorm](#phpstorm)
- [Zed](#zed)
- [Other editors](#other-editors), such as Neovim
- [Command line](#command-line), also for CI and AI agents

Then open a Shopware or Symfony project. The first index takes a moment. Completion and
navigation work when it has finished.

## VS Code

You need VS Code 1.101 or newer. The extension contains the server.

1. Open [Shopware Language Server](https://marketplace.visualstudio.com/items?itemName=shopware.shopware-lsp)
   on the Marketplace, or search for it in the Extensions view.
2. Select **Install**.
3. Open the folder of your Shopware or Symfony project.

For VSCodium, use [Open VSX](https://open-vsx.org/extension/shopware/shopware-lsp).

The extension starts only in projects it recognizes, so other PHP projects are not indexed. If
yours is not recognized, see [the server does not start](#the-server-does-not-start).

### Preview builds

Select **Switch to Pre-Release Version** on the extension page to try new features early, and
**Switch to Release Version** to go back.

To install a certain build by hand:

1. Download the VSIX for your system from
   [GitHub Releases](https://github.com/shopware/shopware-lsp/releases).
2. Run **Extensions: Install from VSIX...** in VS Code.

Versions with an odd minor number, such as `0.3.0`, are previews. Even ones are stable.

## PhpStorm

The server is part of the Shopware plugin. The versions with the server
come from the plugin's EAP channel, which you add once:

1. Open **Settings → Plugins**.
2. Click the gear icon and select **Manage Plugin Repositories**.
3. Add this URL:

   ```text
   https://plugins.jetbrains.com/plugins/eap/17632
   ```

4. Install or update the **Shopware 6 Toolbox** plugin.
5. Restart PhpStorm if it asks you to, and open your project.

PhpStorm keeps its own PHP, Twig and JavaScript support. The server adds what is specific to
Shopware and Symfony. See the [plugin's README](../editors/phpstorm/README.md) for its settings.

## Zed

Install `editors/zed` from this repository with **zed: install dev extension**. You need Rust from
[rustup](https://rustup.rs) to compile it. The server is downloaded automatically.

The [extension's README](../editors/zed/README.md#install) has every step.

## Other editors

Any editor with LSP support works. Install the [command line version](#command-line), and let your
editor start `shopware-lsp` without arguments. It talks over standard input and output.

**Neovim** 0.11 or newer:

```lua
vim.lsp.config('shopware_lsp', {
  cmd = { 'shopware-lsp' },
  filetypes = {
    'php', 'twig', 'xml', 'yaml', 'json', 'javascript', 'typescript', 'vue', 'scss',
  },
  root_markers = { '.config/shopware-lsp.yaml', 'composer.json', 'manifest.xml', '.git' },
})
vim.lsp.enable('shopware_lsp')
```

The server covers one project per process, so start it in the root of your Shopware project, not in
a single plugin inside it. If Neovim picks the plugin's directory, set `root_dir` instead of
`root_markers`.

Some features need [extra requests](custom-commands.md) that your editor has to send.

## Command line

The server is one executable. It needs neither PHP nor Node.js to run.

### npm

With Node.js 22 or newer:

```bash
npx @shopware-ag/shopware-lsp version              # try it
npm install --global @shopware-ag/shopware-lsp     # install it
```

Use `@shopware-ag/shopware-lsp@prerelease` for a preview.

The package downloads the server from GitHub Releases and verifies it, so allow its install script
and access to GitHub. It supports macOS and Linux (glibc) on x64 and arm64, and Windows on x64.

### Homebrew

On macOS and Linux:

```bash
brew install --cask shopware/tap/shopware-lsp
```

### Download

Get `shopware-lsp_<version>_<os>_<arch>.zip` from
[GitHub Releases](https://github.com/shopware/shopware-lsp/releases) and put `shopware-lsp` on
your `PATH`. `checksums.txt` is next to it.

| System | Archives |
|---|---|
| macOS | `darwin_amd64`, `darwin_arm64` |
| Linux with glibc 2.17 or newer | `linux_amd64`, `linux_arm64`, `linux_arm` |
| Alpine and other musl systems | `linux_amd64_musl`, `linux_arm64_musl`, `linux_arm_musl` |
| Windows | `windows_amd64` |

There are also `deb`, `rpm` and `apk` packages.

### Build from source

You need [rustup](https://rustup.rs) and a C compiler:

```bash
git clone https://github.com/shopware/shopware-lsp.git
cd shopware-lsp
cargo build --locked --release -p swlsp-cli
./target/release/shopware-lsp version
```

It reports the version `dev`. Set `SHOPWARE_LSP_VERSION` during the build to change that.

## The server does not start

The server runs only in a Shopware or Symfony project. Check what it finds:

```bash
shopware-lsp --root /path/to/project info
```

If your project has an unusual layout, add a `.config/shopware-lsp.yaml` with `version: 1` to its
root. In VS Code, you can also set `shopwareLSP.activationMode` to `always`.

If results are missing or outdated, rebuild the index with `shopware-lsp index --force`, or with
**Shopware: Force Reindex** in VS Code.

## Next steps

- [See the features](README.md#features) for the files you work on
- [Configure](configuration.md) rules and exclude files
- [Check your code in CI](ci.md)
- [Connect your AI agent](ai-agents.md)
