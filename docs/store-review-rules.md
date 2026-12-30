# Store review rules

The LSP checks patterns that recur in Shopware Store reviews alongside the
[phpstan-shopware rules](phpstan-shopware-parity.md). Some checks use the
current file alone. Others need indexed framework or extension code.
Reviewers still need to verify runtime behavior such as effective permissions
and cleanup on uninstall.

- [Review skills](#review-skills)
- [Preparing the workspace](#preparing-the-workspace)
- [PHP preflight checks](#php-preflight-checks)
- [More review checks](#more-review-checks)
- [Composer dependencies for shipped scripts](#composer-dependencies-for-shipped-scripts)
- [Opting out of the privilege check](#opting-out-of-the-privilege-check)
- [Considered and not added](#considered-and-not-added)

## Review skills

Start the [MCP server](ai-agents.md#setup) in a supported project
and ask the agent to use the skill that fits the review. For example, ask it
to use `shopware-lifecycle-review` to trace which custom fields an extension
creates and what happens to each field when the merchant keeps user data.

| Skill | Review outcome |
| --- | --- |
| [`shopware-store-review`](../crates/cli/skills/shopware-store-review/SKILL.md) | Review a submission from its files alone or verify specific feedback against a revised build. |
| [`shopware-release-review`](../crates/cli/skills/shopware-release-review/SKILL.md) | Match the submitted package to the review, trace fixes into shipped assets and check declared version bounds. |
| [`shopware-lifecycle-review`](../crates/cli/skills/shopware-lifecycle-review/SKILL.md) | Map resource ownership across upgrades, deactivation, both uninstall choices and reinstall. |
| [`shopware-data-access-review`](../crates/cli/skills/shopware-data-access-review/SKILL.md) | Evaluate DAL and SQL alternatives and check whether changing a batch's input skips records. |
| [`shopware-failure-review`](../crates/cli/skills/shopware-failure-review/SKILL.md) | Follow partial writes, retry decisions, payment callbacks and the outcome shown to a merchant. |
| [`shopware-security-review`](../crates/cli/skills/shopware-security-review/SKILL.md) | Trace untrusted input through authorization, ownership and rendering, and check shop isolation in app backends. |
| [`shopware-cart-review`](../crates/cli/skills/shopware-cart-review/SKILL.md) | Compare repeated calculations, mixed items, quantity changes and cart merges. |
| [`shopware-storefront-review`](../crates/cli/skills/shopware-storefront-review/SKILL.md) | Isolate channel, language, cache and visitor-choice effects on the rendered page. |
| [`shopware-administration-review`](../crates/cli/skills/shopware-administration-review/SKILL.md) | Follow asynchronous form state across navigation, failed saves and retries. |

The skills are read-only Markdown shipped in the binary. The client decides
which to load. Reading a skill does not run diagnostics, install the plugin
or modify a shop. The review distinguishes source evidence, observations on
a disposable fixture and scenarios that still need to be tested.

### Reviewing a first submission

Give the agent the submitted ZIP or a checkout. The agent can review the
package without a ticket, prior decision or second build. For example,

> Use `shopware-store-review` for an initial review of this ZIP. Check the
> shipped files and registered features. Show the strongest Store
> recommendation alongside the functional findings. Give a location,
> impact and smallest correction for each. Separate tests that need a shop.

The guide checks the package and its Shopware integration before tracing
merchant workflows. A working feature can still ship a development cache
or depend on a package declared only for development. Conversely, a
settings form may correctly persist a sales-channel override while an
order subscriber reads only the global setting. Trace both sides and
check whether the setting is meant to be shared before reporting it.

Inspect a submitted archive as data and leave its scripts unexecuted. An
agent with only a ZIP can compare files directly. An indexed development
project also gives it LSP diagnostics and navigation. The report should
identify which evidence was available.

For example, with an indexed project ask the agent to run
`shopware_diagnostics` on the extension with `severity` set to `hint`.
If it reports `admin.locale.manual-registration`, check that the same
locale files load automatically on the supported versions. If it reports
`admin.component.inline-lifecycle`, identify the step another extension
needs to override. Include the code with the recommendation so the author
can reproduce the check.

### Checking a resubmission

Give the agent the review thread and read-only access to the earlier and
revised packages. For example, ask it to use `shopware-store-review` to
trace each request in both builds and report what still needs a shop test.
An example involving a field set might produce the following comparison.

| Request | Earlier build | Revised build | Remaining check |
| --- | --- | --- | --- |
| Create the new field set for existing shops | Only the install hook invokes the helper | The update hook invokes the same helper | Upgrade a shop with an existing merchant edit and verify that the helper preserves it |

Compare the same behavior on both sides. A changed file can still contain
the original problem. An unchanged helper may now receive different input
from its caller. Keep disputed requests separate from verified fixes, even
when the revised submission was approved.

## Preparing the workspace

Install the plugin's Composer dependencies before running the checks, or open
the plugin inside a Shopware project. The LSP uses the indexed Shopware
sources to resolve framework methods and inspect their implementations.
The PHP rule `php.redundantOverride` checks all classes, including plugins.
It warns when an override repeats the inherited implementation or only
forwards the same arguments and result to the parent. For example, an empty
`install()` is redundant only when the inherited method is also empty.
An empty override of a method that does work can be intentional.

## PHP preflight checks

These checks belong to `shopware.php.semantic`. The last column lists the
corresponding Store preflight rules in `FriendsOfShopware/agent-skills`.

| Code | Reports | Left alone | Preflight |
| --- | --- | --- | --- |
| `shopware.php.repository.unbounded_search` | `search()` with a `new Criteria()` that has no IDs and that no filter or limit restricts, including chains that only load associations or sort | `searchIds()`, a Criteria passed on to another function, supplied as a parameter or changed by other methods | RUN-04 |
| `shopware.php.system_config.constructor` | a `SystemConfigService` read in `__construct()` | reads in any other method | RUN-01, INT-01 |
| `shopware.php.state.translated_name` | `getName()` of a state machine state compared with a string literal | comparing `getTechnicalName()`, printing the name, comparing two names | COM-04 |
| `shopware.php.message.entity_payload` | a property or constructor parameter of an asynchronous message typed as an entity, an entity collection or a `SalesChannelContext` | classes that are not `AsyncMessageInterface` messages, other methods of the message | RUN-05 |
| `shopware.php.route.get_mutation` | `update()`, `upsert()` or `delete()` on an entity repository inside a route that answers only `GET` or `HEAD` | `create()` (logging a visit), routes that also accept another method, helper methods | SEC-09 |
| `shopware.php.route.acl_missing` | an Admin API route (`_routeScope` `api`) accepting `POST`, `PUT`, `PATCH` or `DELETE` with no `_acl` default on the method or the class | routes with `_acl`, including the empty list; routes without `methods`; other scopes | SEC-01 |
| `shopware.php.filesystem.getcwd` | `getcwd()` | — | INT-04 |
| `shopware.php.function.debug_output` | `print_r()` and `var_export()` that print, `debug_print_backtrace()`, `debug_zval_dump()`, `phpinfo()`, `xdebug_break()`, `xdebug_var_dump()` | `print_r($value, true)` and `var_export($value, true)` | REL-07 |
| `shopware.php.catch.empty` | an empty `catch` of `\Throwable` or `\Exception` without a comment | a catch of a specific exception, a block with a comment | UI-03, INT-01 |

They are warnings and on by default. Switch one off with
`diagnostics.rules.<code>`, or suppress one place with
`@phpstan-ignore <code>` or `@noinspection <code>`.

## More review checks

These rules are enabled by default. Use `shopware-lsp check --severity hint`
to include the hints in CLI output. Set a rule to `off` in `diagnostics.rules`
to disable it. The Administration domain owns the JavaScript checks and
the comparison between routes and role grants.

| Code | Severity | What to review |
| --- | --- | --- |
| `admin.locale.manual-registration` | warning | From Shopware 6.1, remove a top-level `Shopware.Locale.extend` call that repeats a matching JSON import from a `snippet` directory. Destructured aliases are recognized. Dynamic dictionaries and unknown versions are skipped. |
| `admin.component.inline-lifecycle` | hint | Move inline `created` or `mounted` logic into an overridable method. Empty hooks and a single call to a component method are fine. |
| `admin.privilege.route-mismatch` | warning | Check a literal Symfony route `_acl` permission when a single local grant differs by one character or one trailing name segment. The operation and vendor prefix must agree. A known external grant prevents the warning. |
| `shopware.php.context.cli_in_route` | warning | Use the request context in route actions. Commands, scheduled tasks and other methods without route attributes are skipped. |
| `shopware.php.catch.silent_fallback` | warning | Explain or handle broad catches that return only `[]`, `false` or `null`. A comment in the block records an intentional fallback. |
| `shopware.migration_step.timestamp_sequence` | hint | Review at least three timestamps in one directory that advance in one-second steps near a round million or align to 100- or 100,000-second intervals. Use `bin/console database:create-migration` for new steps. Keep released timestamps unchanged. |
| `admin.component.console-only-catch` | warning | Handle a failure that only reaches `console.error` or `console.warn`. The check covers a single logging statement in a catch block or Promise catch callback. |
| `admin.component.legacy-unmount` | warning | From Shopware 6.7, rename `beforeDestroy` to `beforeUnmount` or `destroyed` to `unmounted`. The quick fix preserves the body. Components declaring both names are skipped. |
| `shopware.javascript.debug_output` | hint | Review unguarded `console.log`, `console.debug` and `console.trace` statements under Administration or Storefront sources. Test files and conditional calls are skipped. |
| `shopware.php.plugin.redundant_config_delete` | warning | From 6.3.5, check explicit `deletePluginConfiguration($this)` in a plugin's `uninstall` method. Shopware handles declared settings when user data may be deleted. Review SQL deletes matching the whole plugin namespace for custom keys that still need cleanup. Individual keys and additional filters are skipped. |
| `shopware.php.repository.ids_only` | warning | Consider `searchIds()` when a DAL or sales channel search is followed by `getIds()` or `getEntities()->getIds()`. Stored results may have other consumers and are left alone. |
| `shopware.snippet.core-collision` | hint | Compare a string with the related core definition for the same full key, application and locale. Disable the hint on intentional overrides. |

### Kernel listeners for a single route

The `shopware.php.listener.route_condition` rule looks for a listener that returns
early unless the request matches one literal route. It follows a local request
or route variable and recognizes Symfony event constants, aliases and listener
attributes even in standalone plugins. Global work before the guard, nested
checks and route prefixes are left alone.

For request and response listeners, prefer the named event for the route,
such as `frontend.home.page.request`. Check listener ordering before switching.
The corresponding `.controller` event is available from Shopware 6.6.10.

Shopware has no per-route `kernel.controller_arguments` equivalent. The rule
only reports these listeners when the guarded method writes directly to an
entity repository. If a write depends on validation, prefer a domain event
that runs afterwards. For example, on Shopware 6.5 and later, profile field
changes can use `CustomerEvents::MAPPING_CUSTOMER_PROFILE_SAVE`.

### Configuration reads in event handlers

When a parameter implements `ShopwareSalesChannelEvent`,
the handler can get the channel ID through the event. The configuration check
flags a missing second argument on scalar getters. An explicit scope, including
an intentional global read, is left alone in these event handlers.

### Component snippet imports

From Shopware 6.1, the module snippet check also covers top-level component
registrations, extensions and overrides. It looks for a direct match between a
locale and a default import from a snippet directory. An extensionless import
requires matching translations in the JSON index. Merged dictionaries and
different locale names are skipped.

## Composer dependencies for shipped scripts

Enable Store validation in the extension's `.shopware-extension.yml` to include
the `shopware.store.asset-dependency` warning.

```yaml
validation:
  store_compliance: true
```

An indexed `main.js` or `main.ts` under `Resources/app/administration/src`
or `Resources/app/storefront/src` signals a dependency on the corresponding
Composer package. Both the root and `src/` layouts are supported. The
check respects `shopware/platform` and skips optional packages in `suggest`.

## Opting out of the privilege check

A missing `_acl` does not prove a missing check: when the route writes
through a repository with the caller's context, the DAL checks the
privileges. A route that needs no privilege of its own says so with an
empty list, which Shopware treats like no `_acl` at all:

```php
#[Route(path: '/api/_action/acme/preview', defaults: ['_acl' => []], methods: ['POST'])]
```

The declaration can also sit on the class, for all its routes.

## Considered and not added

- **Blanket rules for raw SQL, broad catches, inline styles and build artifacts by file name.**
  The review history has valid counterexamples for each.
- **Twig `raw` on configuration values, consent, cache variation, cleanup,
  payment callbacks.** They need the rendered page, a running shop or the
  intent of the extension.
