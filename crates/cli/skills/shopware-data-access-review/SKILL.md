---
name: shopware-data-access-review
description: Review Shopware 6 DAL and DBAL choices, imports, scheduled backfills and repository pagination. Use when correctness depends on query semantics, a changing result set or the cost of a complete run.
---

# Trace the full data operation

Follow the call from its route, task, command or migration to the consumer. Identify the intended record set, read or write frequency, ordering, relevant version and sales channel, and what the caller actually uses. Follow helpers that modify Criteria or SQL parameters. Use `shopware_definition` and `shopware_references` when available.

## Locate work that crosses framework boundaries

Start from injected connections, query builders and repositories. Group call sites by trigger. For each direct table access name the table, operation and supported equivalent, then check what that substitution would change. For instance, a runtime product ID lookup may fit repository criteria with the caller's context. A reporting join may have no equivalent. Check whether the calling route or event already supplies a context before accepting a newly created default or CLI context.

## Evaluate a concrete alternative

For a DBAL operation, trace the connection first. A staging copy can have the same tables as the running shop. A repository or configuration service bound to the live database would change the wrong records. Verify the target and the entity definition before proposing a DAL path.

Check which context the caller can supply. Inspect the actual event or message at the supported version before asking a subscriber to pass through a context it may never receive. Compare translations, inheritance, version IDs, field serialization, event delivery and indexing. Check for an explicit reindex or separate event before reporting a missing side effect.

A schema migration, aggregate report or specialized bulk operation may require SQL. Recommend a replacement only when you can name a supported equivalent and show the benefit. For a repository search, verify whether the result is used for more than IDs before proposing `searchIds()`. Distinguish a small bounded lookup from work repeated per order or product.

Check the service behind the table. For a direct `system_config` read or write, compare scope, inheritance, value encoding and invalidation with the configuration service. A lookup of the effective value can give the wrong answer when the actual question is whether an explicit channel override exists. When storing a growing result set as a setting, estimate the data loaded by unrelated configuration reads.

For an aggregation or ID lookup, try one translated or versioned record and one excluded record. Compare the result set under the caller's context. A literal SQL query in a migration and the same query on each storefront render can warrant different recommendations. Name the path and its frequency.

## Count the work behind one page

Trace a list or preview through its controller, helpers and response. Identify where the first limit takes effect. Slicing the response after loading or pricing the whole catalog still does the full computation. Inspect secondary response fields for a second unbounded list.

Count database and remote calls for one row and for a full page. Include calls hidden inside a service or loop. Two sequential requests per property produce 50 requests for 25 properties even with one database query. Check batching, cache keys and invalidation before suggesting a per-row fetch, a queued refresh or a shared aggregate. Distinguish a count derived from source from measured latency.

## Check completeness on a changing dataset

Trace the filter, sort key, tie breaker, offset or cursor, stop condition and checkpoint. Test the boundary just beyond a full page. In a disposable fixture, give five eligible records stable IDs and a page size of two. Record the selected IDs and the values that change after each page.

Check the stopping condition against the effective limit after framework caps. A first page shorter than the requested size can still have a successor. Include equal sort values and an exact multiple of the effective page size. For a batch that can be disabled, distinguish blocking a new run from stranding already accepted work.

For example, if writing a processed flag removes rows from the next query, advancing the offset by two can skip the third and fourth records. Check the actual predicate and whether selection was snapshotted first. With an immutable set the same offset can be correct. For resumable work, compare an uninterrupted run with a restart after the first completed batch.

Report the missing or repeated IDs, the responsible predicate and write locations, and a regression assertion for the intended selection. For a performance concern, give a query count or measured comparison under the same fixture. Label any unexecuted experiment as pending. Leave the merchant's database unchanged.
