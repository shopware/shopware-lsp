---
name: shopware-failure-review
description: Review failure handling in Shopware 6 integrations, payment handlers, subscribers, queue handlers and scheduled tasks. Trace swallowed errors, payment callbacks, partial writes, retry behavior and the result shown to the merchant.
---

# Reconstruct one failed execution

Search PHP catches and JavaScript rejection handlers for an empty body, a default value, a console call or a success response. Start with the one whose caller saves, deletes, advances a job or displays success. Follow it back to the registered operation. Use `shopware_references` to find callers that interpret an empty result, status flag or exception differently. Check the shipped client as well as editable source.

## Find the point where a failure changes the outcome

- List each fallible operation in execution order. Mark local writes, transaction boundaries, external effects, completion flags and notification of the caller.
- For the relevant exception type, check whether it reaches this handler on the installed version. Trace any rollback, retry, queue acknowledgement or error state through framework code and configuration. Record what would be logged and what an operator can do next.
- Compare an expected absence with a service failure. An optional recommendation widget can intentionally show no items. The same empty result can be misleading if an import interprets it as a complete catalog.
- Check the caller's promise. A success message might mean queued, saved locally or delivered. Identify which result the implementation actually guarantees.
- Trace the recovery code itself. Resolve methods called only during failure, including inherited helpers and traits. Check whether a failed notification, cleanup or retry can replace the original exception before the job state is saved. Verify the next attempt can still identify the failed operation.

If a catch spans parsing, fetching, transformation and persistence, identify the smallest operation that can recover locally. Compare the effect of an expected decoding failure with an unexpected failure later in the block. Narrow the boundary only when those failures need different handling. Trace the caller's existing logging and notification path to avoid duplicate messages.

For an Administration action, compare the response status and payload with the branch taken by the JavaScript client. A success status carrying a failure flag can leave the success handler in control. Verify the actual consumer before recommending a contract change. Test an absent response, an error payload and a successful retry. Check the notification text, loading state and persisted result together.

On resubmission, repeat the failed operation on paper in both builds. Changing `console.error` to `console.warn` can leave the caller with the same silent fallback. If the new code calls a logger, check which implementation the container actually injects. A constructor default can discard messages.

## Reconcile a payment with its provider

For a payment handler or provider callback, trace the browser return and the server notification separately. Either can arrive first, twice or never.

- **Authenticity.** Check that the provider's signature or a lookup at the provider confirms the result before any state changes. Follow an empty or missing secret through the comparison. Verify that credentials come from the order's sales channel.
- **Identity.** Compare the provider reference, amount and currency with the intended order transaction. A valid notification for one payment must not settle another. Status values in the return URL are claims by the browser.
- **State.** Compare technical state names, not translated labels. Check what a late failure or a repeated success does to a transaction that is already paid, cancelled or refunded.
- **Remote success, local failure.** For each capture, refund or remote order, find what identifies the attempt before the request leaves. A uniqueness check on the stored result comes too late. Trace what the next attempt sees after a timeout with an unknown outcome, and whether it asks the provider, reuses the same idempotency key or charges again.

Check which protections the core payment flow already supplies on the target version before reporting a missing one. A failed local write must remain visible and recoverable, not appear as a completed payment.

## Propose a distinguishing test

Use a local fake transport or existing integration fixture. Never contact a live provider or replay a real job during review. Compare the normal path with the relevant failure point.

| Failure point | Evidence to capture |
| --- | --- |
| Before any effect | What the caller sees, whether an attempt can be retried and whether completion was marked prematurely |
| After a local write, before remote completion | Persisted state, next selection criteria and whether the item is stranded |
| After remote success, before saving the acknowledgement | Whether the next attempt reconciles the previous operation or delivers it twice |
| Provider notification repeated, or with another amount or transaction | Final transaction state and the number of captures or refunds sent |
| Last permitted attempt | Whether the handler reports exhaustion or silently substitutes a value that looks successful |

Report one concrete path from trigger through handling to business impact. Cite the handling and decision locations, and include a regression assertion. If retry policy or the intended fallback is unknown, identify the missing evidence. A large try block, a broad catch or a lack of logging alone is insufficient.
