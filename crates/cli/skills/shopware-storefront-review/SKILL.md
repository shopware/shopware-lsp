---
name: shopware-storefront-review
description: Review Shopware 6 storefront behavior across sales channels, languages, cache hits and visitor choices. Use for inherited configuration, stale rendered content and optional third-party scripts.
---

# Compare storefront states

Choose one visible output or optional integration. Trace its input from configuration, event or page loader through the Twig block and JavaScript initialization. Check the installed Shopware version, active theme, reachable template and effective configuration. Use `shopware_definition` and `shopware_references` to follow the actual service and template overrides when available.

## Establish the reach of the change

Start at the loaded Twig block and its parent. Compare the original children, output and extension points with the replacement. For an addition, check whether a narrower block or a parent call preserves surrounding content. A new block has no parent to restore. A deliberate replacement may need to suppress it.

Follow a rendered element to its stylesheet and plugin registration. Check if a global selector or `!important` declaration also matches core controls outside the plugin. Name one affected screen and compare selector specificity and import order. For inline scripts or page-wide listeners, check whether multiple widget instances initialize twice or act on the first matching element. Distinguish data embedded for a plugin from executable inline behavior.

## Connect both sides of the feature

Compare the stored configuration option ID with the exact value tested by PHP, Twig and the shipped script. Preserve capitalization and distinguish labels from values. A branch expecting `providerA` can be unreachable when the selector saves `ProviderA`. Check normalized values and older saved options before concluding that the branch is dead.

Follow the same channel and enabled flag through rendering and subsequent actions, including subscribers and background work. A disabled channel can hide a field while an order subscriber still writes its value. Check a channel-specific setting against its paired server-side operation and distinguish a merchant's integration switch from the visitor's choice.

## Isolate the variable

In an authorized disposable fixture, use synthetic values and record the selected channel, language, setting, cache state and observed output. Vary one input at a time.

- **Channel inheritance.** Give channel A an explicit zero, empty string or false where allowed. Let B inherit a nonempty global value. Compare the Administration save payload, stored override, effective read and rendered output. Reset A to inherit and reload both. Check the target version's merge behavior before recommending a different storage format.
- **Language fallback.** Use distinct translations, then leave one translation absent. Determine the configured fallback chain and compare it with the rendered text. Distinguish an absent translation from a value carried over from the previous render.
- **Cache behavior.** Establish cold results first. Warm with A, request B, then reverse the order from a clean fixture. Verify cache hits. Change one dependency. Compare the tag attached on a read with the tag invalidated on a write, including the channel ID. Check the core route's tag builder and when it and the hook became available. Separate server HTML from later browser updates.
- **Visitor choices.** For an integration the extension promises to gate, trace refusal, opt-in, withdrawal and reload. Keep the previous feature state when withdrawing the preference. Check that both the reader and cleanup code honor the new choice. Observe initialization and outgoing requests with a local test endpoint or browser fixture. Include lazy loads. A rendered tag alone does not show that a request ran.

## Explain the mismatch

Give the smallest pair of states that differ unexpectedly, the expected values and their source, the observed values, and the first layer where they diverge. Point to the responsible files and a targeted regression check. If no shop or browser is available, distinguish the source trace from the pending observation. Avoid blanket cache disabling or legal conclusions from a code review.
