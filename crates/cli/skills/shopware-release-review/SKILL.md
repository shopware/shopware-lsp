---
name: shopware-release-review
description: Review a Shopware 6 submission ZIP or resubmission for build identity, source and bundle consistency, packaging leftovers and compatibility with the declared Shopware versions.
---

# Verify the delivered build

Use a read-only archive listing and inspect individual files as data. Leave submitted code, dependency installers and build scripts unexecuted. Record the attachment or build ID and the package identity from the root Composer file or app manifest. Match the appropriate release line before comparing archives. A renamed ZIP can contain identical files, and a ZIP attached to a ticket can contain screenshots instead of an extension.

## Review one build

- Compare the package root with the runtime entry points. Look for source maps, duplicate or backup templates, caches, development tooling such as `satis.json`, tests and dependency trees shipped by accident. Check actual imports and any asset manifest before proposing removal. Keep runtime libraries and required chunks.
- Pair each Administration and Storefront entry with its built output. Inspect the loaded JavaScript for forgotten console calls even if the editable source is clean. Distinguish vendor code and conditional diagnostics. Identify the originating module before recommending a rebuild.
- Compare each required surface with Composer `require`. A `require-dev` entry cannot supply a runtime dependency on its own. Check platform packages, optional integrations and fallbacks. A directory name alone does not establish a dependency. Confirm what the extension registers and consumes.
- Resolve the plugin class through the declared autoload mapping. Follow a third-party class used at runtime to its actual supplier. Check the target version's Composer installation path, `executeComposerCommands()` and any bundled dependencies before recommending a change. For a manual autoloader or a hardcoded plugin folder, verify the path exists in the delivered layout and under another install location.

## Follow one feature to the shipped artifact

1. Start at a visible feature or the behavior under dispute. Find the source entry point and the registration, import or template that makes it reachable. Follow dynamically loaded chunks too.
2. Pick a distinctive request path, translation key, option or message. Compare the submitted source with the assets actually loaded. For a resubmission check the earlier build too. Account for minification, split bundles, framework assets and conditional imports. An absent literal alone is inconclusive.
3. When a path changed, check installation under a URL prefix as well as the domain root. For a renamed bundle, establish whether the old output is still referenced. Distinguish stale shipping clutter from a live regression.

## Verify the compatibility claim

Read the actual Composer intervals and the dependencies required by each shipped feature. Trace the earliest relevant framework class, event, component binding or method to the minimum supported version. Check the shape of data exchanged across the boundary, such as a form posting an array to a route that previously accepted a scalar. Check a later supported version when the contract changed. Inspect fallback branches before recommending a higher minimum. Report an untested range separately from a demonstrated incompatibility.

When a dependency moves from development to runtime requirements, recheck its version interval together with the other Shopware packages. A newly required package can also restrict the whole extension to a handful of patch releases. Compare the intersection with the release line the author promises.

Report the exact build, relevant source and shipped paths, distinguishing evidence and expected behavior. Separate confirmed stale output, missing evidence and untested version combinations. When a browser is required, give a disposable fixture and the specific asset and behavior to observe.
