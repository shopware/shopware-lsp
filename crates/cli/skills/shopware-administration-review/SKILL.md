---
name: shopware-administration-review
description: Review Shopware 6 Administration components, overrides and forms for stale asynchronous state, lost edits or misleading success feedback across merchant interactions.
---

# Follow a merchant interaction through the Administration

Start with the registered module route, component and template used in the submitted build. Check the loaded Administration assets even if the editable source is absent. If only a compiled bundle is available, say which interactions you can verify and request the matching source or a UI observation for the rest.

Compare a custom control with the standard Shopware control for the target version. Identify which required behavior differs, such as validation, inherited values or keyboard selection. Follow any DOM query into a child component. Check whether it relies on private markup that changes on rerender and whether a supported prop, event or component method covers the same operation. Follow the override chain before deciding that a handler is missing.

For a template extension, compare each disputed block name with the actual base template and intervening overrides. A new column can introduce its own nested block inside an existing grid block. Check which parent content exists and what the merchant loses before recommending a parent call.

## Check how the module extends Shopware

Start at `main.js` or `main.ts`. Pair each registration with the route, template or consumer that uses it. When only a public script exists, check whether the plugin injects a script or mounts the UI by hand instead of using the Administration build. Trace the actual loader before reporting a missing entry point.

Compare new module names, components and snippet keys with existing registrations. An override should target the actual core name. New names need a distinct namespace. Check for duplicate snippet registration when the version already loads the locale files.

Read `created` and `mounted` in the registered component. If a hook mixes several loads or writes inline, identify the particular step another extension would have to replace and suggest a named overridable method. A hook that already delegates to a method needs no extraction. Check that visible labels, notifications and empty states follow the active locale.

## Trace one edit all the way back

Pick a changed value that differs from the default. Locate the child component in the installed Administration or UI library and follow any wrapper. Match its input prop and emitted update event to the parent's binding. For example, `v-model:checked` listens for `update:checked`. A selector that emits only `update:value` can appear to change without updating the property read by Save. Check the specific component at the supported version boundaries before recommending a binding. Similar-looking controls can have different contracts.

Trace the new value through parent state, request serialization and reload. Verify that a computed getter does not write back to its own input during rendering. Separate a binding mismatch from a later overwrite or a stale bundle.

## Track who owns the displayed state

Identify the selected record ID, language and active filter. Trace where a route change, watcher, store action or component event changes those values. For each asynchronous operation, record which ID it starts with, which state its completion replaces and who clears loading and dirty flags. A parent component or shared service may already handle errors and cancellation.

## Choose a sequence that separates the explanations

Use a disposable UI fixture or component test with controlled promises and synthetic records. If only source is available, describe the ordering and the expected assertion.

- **Selection changes.** Start loading record A, select B and finish B before A. Compare the route, displayed values and ID used by Save. Check whether navigation replaces the component or a late response can still write to the current store.
- **Save fails.** Change one translated field and reject the save in the fixture. Check the visible message, pending state and unsaved edit. Retry once and reload. Verify the value persisted in the intended language and record.
- **Validation returns early.** Submit an invalid value before any request starts. Check that the spinner clears and the button becomes usable after correction. Also test a transport failure with no response object. An error handler can itself fail before displaying feedback.
- **List changes.** While a search is pending, change the filter or page. Return the old result last. Check the rows, total and selected IDs together. Verify what a subsequent bulk action would target without executing it.
- **Component reopens.** Close and reopen the view, then emit a single change. Compare the number of requests with the expected behavior and follow any duplicate listener back to registration and cleanup.

Report the first divergent state with the event order, affected component and handler locations, expected UI and stored values, and observed result. Distinguish a demonstrated lost edit from a possible timing issue. Leave the merchant's records untouched.
