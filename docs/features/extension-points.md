# Extending Shopware

Two questions come up in almost every plugin: *how do I change this?* and *what runs here
already?* The server answers both from the source of the installed Shopware.

- [How do I change this?](#how-do-i-change-this)
- [Run order](#run-order)
- [Which extensions change the same block?](#which-extensions-change-the-same-block)
- [Which extensions change the same Administration component?](#which-extensions-change-the-same-administration-component)

## How do I change this?

Lists every way to change what a route, service or class does, and writes the code for the
one you pick.

| Where | How |
|---|---|
| Code action | **Shopware: How do I change …?** on route names in PHP and Twig, service references in XML and YAML, and classes and methods in PHP |
| VS Code command palette | **Shopware: How Do I Change This?…** takes a route name, route path, service ID or class |
| AI agents | The `shopware_extension_points` tool |

The action is not offered in your own classes. You get these ways, best first:

1. **Extensions** (`Shopware\Core\Framework\Extensions\Extension`): a subscriber that runs
   before the operation, after it, or when it fails if the installed version supports that.
2. **Events**: a listener for an event that the code dispatches.
3. **Decoration**: a decorator of the abstract class with `getDecorated()`, or of an
   interface of the same vendor. Every method forwards to the decorated service. Existing
   decorators are listed.

The generated class registers itself through attributes and `EventSubscriberInterface`. Your
plugin has to register it as a service with `autowire` and `autoconfigure`.

**What is searched:** for a route or a method, only what that method reaches in its own
class counts. Parent classes and the decorators its vendor ships are included. Look up
other services it calls by name. Classes marked `@internal` are left out.

## Run order

Shows everything that runs at one place, in order and with priorities.

| Where | How |
|---|---|
| Code action | **Shopware: What runs for …, in what order?** on event names, service tags, routes, services, classes and methods |
| VS Code command palette | **Shopware: What Runs Here, in What Order?…** takes an event, tag, route name, service ID or class |
| Code lens | Above your classes and listeners, such as "Runs 4th of 10 in shopware.cart.processor", "Wrapped by 2 decorators" or "Never runs: No service is registered for the class" |
| AI agents | The `shopware_run_order` tool |

The action appears when more than one thing runs there, or when a listener of yours does
not run. You can see:

- **Decorators** of a service, outermost first. That is the order of a call.
- **Services with a tag**, such as `shopware.cart.processor`. A decorator stands in the
  place of the service it decorates.
- **Listeners** of an event. A Shopware extension has one list for each phase. For a route
  or service, the events it publishes count.

Entries of your project are marked. Your listeners that never run are listed with the
reason, and so is everything of a plugin that is not active.

### Reading the code lenses

- A range such as "Runs 2nd to 4th of 9" means that several listeners share a priority.
  Their order is assumed.
- A class that runs alone has no lens.
- A method that listens to more than three events has one lens for all of them.
- The lenses need a client that supports `shopware.showRunOrder`. `features.codeLens` turns
  them off with all others.

### Where the order comes from

The order follows the rules of Symfony's container: the priorities from tags,
`#[AutoconfigureTag]`, `#[AsTaggedItem]`, `#[AsEventListener]`, `#[AsDecorator]`,
`getDefaultPriority()` and `getSubscribedEvents()`, then the order of registration. Tag
names may be class constants, in PHP and as `!php/const Contract::TAG` in YAML.

**Which plugins are active** is stored in the shop's database, which the server does not
read. It uses the container that Shopware compiles in a debug environment such as `dev`
(`var/cache/<env>/*DebugContainer.xml`, but not `test`). Clear the shop's cache when that
is out of date. Without a container, every extension counts. So does a plugin that the
container does not know. The answer says which of these applies.

**What stays unknown without a running shop:**

- The order of equal priorities across files. It is marked as assumed: Shopware first, then
  plugins, then Symfony.
- What a compiler pass adds or removes when the container is built, such as telemetry
  listeners that a setting turns off. With a compiled container, services that it leaves
  out are not listed.

## Which extensions change the same block?

A code lens above a Twig block names the other extensions that override it, such as
"Also overridden by MollieShopware and SwagPayPal (without parent())". A click opens their
overrides.

An override without `parent()` can drop what other extensions add to the block. That makes
the lens a good first look when two plugins do not work together.

It works in Storefront, document and Administration templates. In the Administration, it
compares the `Component.override` templates and `.override.vue` files of one component.
Every extension in the workspace counts, active or not. The lens says nothing about the
order, which depends on template priorities, the installed extensions and the theme.

## Which extensions change the same Administration component?

In the script of a `Component.override()`, a code lens names the other extensions that
override the same component, such as "Also overridden by MolliePayments and SwagPayPal". A
click opens their overrides. `.override.vue` files count too.

More lenses show where they really meet: above each method, computed property and data field
that another extension defines under the same name.

| Lens | Meaning |
|---|---|
| "Also defined by MolliePayments" | Both define it, and neither is known to drop the other |
| "Also defined by MolliePayments (without $super)" | MolliePayments does not call `this.$super`, so your code may never run |
| "Also defined by MolliePayments, no $super here" | Your code does not call `this.$super`, so theirs may never run |
| "Overridden by MolliePayments" | You are looking at the original component |

- The names also meet when the original component does not have them. Two extensions that both
  add a method `loadConfig()` get the one of whichever is loaded last.
- A data field has no `$super`. The last value wins.
- Hooks such as `created()` and watchers have no lens, because Vue runs all of them. Props and
  injected services have none either.
- "without $super" is left out when the function is imported, because its code is not checked.
- As with blocks, every extension in the workspace counts, and the lens says nothing about the
  order.
