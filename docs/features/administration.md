# Administration

The server understands the Vue components of the Shopware Administration: Shopware's own,
those of the Meteor library and yours. It works in Twig templates, JavaScript, TypeScript and
`.vue` files, including changes you have not saved yet.

- [Components in templates](#components-in-templates)
- [Extending components](#extending-components)
- [Component code](#component-code)
- [Types and entity fields](#types-and-entity-fields)
- [Modules, routes and permissions](#modules-routes-and-permissions)
- [Services, stores and other registries](#services-stores-and-other-registries)
- [CMS elements and blocks](#cms-elements-and-blocks)
- [Navigation and refactoring](#navigation-and-refactoring)
- [Upgrades and code quality](#upgrades-and-code-quality)
- [Generating API services](#generating-api-services)
- [Checking API requests](#checking-api-requests)

Related pages: [criteria and entities](dal.md#fields-in-the-administration),
[snippets](snippets-and-config.md#snippets) and
[generated modules](../admin-modules.md).

## Components in templates

| Type | To complete |
|---|---|
| `<sw-` or `<mt-` | Component tags |
| an attribute, or `:` | Props, with type, default and whether they are required |
| the value of a prop | The allowed values |
| `@` | Events |
| `#` | Slots, and the values a slot passes: `#item="{ item }"` |
| `v-model:` | Models |
| `v-` | Vue's directives and your own |
| `{{` | Members of the component |
| `$t('` | Snippets |

Hover on a tag shows the whole component. Go to Definition works on tags, props, events and
slots.

The contract of a component is complete: it includes parents, mixins, overrides and
`<script setup>` with imported types. A component that passes `$attrs` on to another one also
offers the props and events of that one. So `<mt-card>` offers `title` from Meteor next to
`position-identifier` from Shopware.

Also supported:

- `<component :is="…">`, when its possible components are known
- `v-bind="{ … }"` objects, which are checked like single props
- components that are imported or registered locally
- slot names with variables, such as ``column-${property}``

**Reported problems:** unknown components, missing required props, wrong types and values,
misspelled props, events, slots and models, a `v-model` that cannot be written, and deprecated
components and props. **Quick fixes** correct typos and add missing props with a fitting value.

`{{ }}` belongs to Vue in these templates, so Storefront functions and filters are not offered.
Product export templates such as `body.xml.twig` keep them.

## Extending components

- `Component.extend()` and `Component.override()` complete component names, and a parent that
  does not exist is reported. So is an override of a `sw-` component that does not exist, which
  Shopware ignores.
- Blocks complete with those of the parent. A misspelled one is reported. Variables such as
  `item` and `column` stay typed inside an override.
- `this.$super('')` completes the methods and computed properties of the original.
- A code lens names
  [other extensions that override the same block](extension-points.md#which-extensions-change-the-same-block),
  and those that override the same
  [component, method, computed property or data field](extension-points.md#which-extensions-change-the-same-administration-component).

**Native blocks** (`<sw-block>`, experimental since Shopware 6.7.16) work beside Twig blocks.
In an `.override.vue` file, `<sw-block extends="…">` completes the blocks of the component.
Shopware silently ignores an unknown name, so it is reported. A block override that is nested,
conditional or repeated is reported too.

## Component code

After `this.`, you get props, data, computed properties, methods, injected services and Vue's
own members, including those from parents and mixins. Values returned from `setup()` are
included.

- `this.$refs.` completes the refs of the template, and `$refs.grid.` the members of that
  component. `$emit('')` completes the component's events.
- Signature help and parameter hints work for methods and store actions.
- `$event` has the type that the component sends.
- Code in the `${…}` of a template string works like any other code.

Members that do not exist are reported when the component is fully known.

## Types and entity fields

Types come from TypeScript declarations, or are inferred from JavaScript. The result of
`this.repositoryFactory.create('product').search(…)` is a product collection, and its type is
kept when you assign it to `this.items` and use it in `v-for`.

**Entity fields** complete in templates and code: `product.manufacturer.name`. They come from the
generated `EntitySchema` types of your project, or else from the PHP definitions, including the
fields that extensions add under `extensions`.

**Store values** work the same way, for your own Pinia stores too:
`Shopware.Store.get('swOrderDetail').order.`, members taken with `mapState` and `mapActions`, and
`this` and `state` inside the store. State without a declared type gets the type of the typed
parameter that an action writes to it. A getter without one gets the type of the state it returns.

**Services** offer the members of the class or object behind them, in `this.mediaService.` as well as
in `Shopware.Service('mediaService').`. Your own services work too when they are registered with
`addServiceProvider`. A method has the type it declares or that is evident from its code, such as
`this.httpClient.get<Item>(url)`. When nothing in the code says what an API request answers, the
type comes from the PHP controller of the route: `new JsonResponse(['total' => $total])` offers
`total` after `(await this.reportService.load()).`, and `userService.getUser()` answers the `user`
entity. Go to definition on such a field opens the controller. Files, empty responses and data
the PHP code gives no type for stay unknown. Inside a class, `this.` offers the members of the
class and of those it extends.

**Variables** keep the type of their value: `const order = await this.orderRepository.get(id)`.
For a `let` variable, the assignments before the cursor count. When several are possible, such as
in an `if`, you get the members of all of them. Object and array literals have the type of what is
in them, including what the code adds later with `item.name = …` or `items.push(…)`.

**Functions** have the type of what they return, also when that is a local variable:
`const criteria = new Criteria(1, 25); return criteria;`. An override that returns
`this.$super('orderCriteria')` has the type of the member it overrides. The members of `Criteria`
are built in, so they complete without an installed Administration.

**Callback parameters** have the type of what the callback receives:
`this.order.lineItems.map((item) => item.label)`. This covers the methods of arrays, collections,
`Map` and `Set`, the result of a promise in `then`, `for (const item of items)`, and every function
whose TypeScript type says what it passes to its callback.

**Props typed only as `Object` or `Array`** get the type of what the parent templates pass. The
parents have to agree. Members of such a prop are never reported as unknown.

**List components** such as `sw-data-grid`, `sw-entity-listing` and `sw-entity-single-select` pass
an `item` with the type of the list you give them.

## Modules, routes and permissions

- Module names and routes complete in code, in `this.$router.push()` and in `:to`, `:route` and
  `:router-link`. Missing ones are reported. Nested routes and those added by
  `routeMiddleware` are included.
- Permissions complete in `acl.can()`, in `privilege` fields of routes and menus, and in
  dependencies. Unknown ones are reported.

## Services, stores and other registries

These complete by name, lead to their registration and are part of Find References:

| Registry | Example |
|---|---|
| Services | `Shopware.Service('…')`, `inject`, middleware and decorators |
| Pinia stores, with their state, getters and actions | `Shopware.Store.get('…')` |
| Mixins, filters and directives | `Filter.getByName('…')`, `v-tooltip` |
| Component and module registries | `getComponentRegistry().get('…')` |
| Containers | `Application.getContainer('…')` |
| `Shopware.Context` and `Shopware.Utils` | Typed members, and typos are reported |
| `Shopware.Utils.EventBus` | Event names and payloads, checked for known events |

## CMS elements and blocks

Names from `registerCmsElement` and `registerCmsBlock` complete in lookups and slots, and so do
their component, configuration and preview components. Missing ones are reported. The same data
helps in [Storefront templates](twig.md#cms-elements-and-blocks).

## Navigation and refactoring

- **Find References and Rename** work across templates and code for components, props, events,
  slots, methods, services, stores and mixins. A rename keeps `camelCase` in code and
  `kebab-case` in markup, and stops when names would clash. Models, permissions, modules and
  Meteor components cannot be renamed.
- **Call hierarchy** shows which components, stores and templates call a method.
- **Code lenses** link a component with its template and extensions.
- **Linked editing** changes the opening and closing tag together.
- **Symbol search** finds components, props (`help-text`), events (`@save`), slots (`#actions`),
  modules, services, stores and permissions.
- Outline, folding and selection work in templates and code.

## Upgrades and code quality

The server reports old components such as `sw-button` and converts them to Meteor
(`mt-button`). It finds the old slot syntax, legacy `$tc()` calls and other patterns that
Shopware's own ESLint rules know. See
[`shopware.admin.migration`](../inspections.md#shopwareadminmigration) and
[`shopware.admin.code_quality`](../inspections.md#shopwareadmincode_quality).

## Generating API services

**Generate Administration API service**, on the class of a PHP controller, writes a typed
TypeScript service for its Admin API actions: the routes of the `api` scope below `/api/`. The
service registers itself, is declared on the `ServiceContainer` type and is imported from
`main.ts` or `main.js`.

- **Where:** in the Administration of the controller's bundle, in the directory that already has
  services, or else `src/service`. For a controller of Shopware itself, it is
  `src/core/service/api`.
- **Existing services** are extended, never replaced. The action then reads **Add N missing
  actions to Administration API service**. On a single action, it is **Add … to Administration
  API service**. JavaScript services get the same methods without types.
- **Names** that `ApiService` already uses get the HTTP method appended, such as `deletePost`.

### Keeping a service in step with its controller

A generated service names its controller in a comment:

```ts
/**
 * @admin-api-client Swag\Example\Controller\SyncController
 */
```

- **An outdated service is reported** on that line, with what differs: `status() is missing, run()
  is outdated`. The quick fix updates the file. `shopware-lsp check --fix` does it from a terminal,
  and `shopware-lsp check` fails in CI when somebody forgot it (see
  [`admin.api.client-outdated`](../inspections.md#rule-adminapiclient-outdated)). On the PHP class,
  the action is **Update Administration API service**.
- **Starting from the script** works too: write only the comment into a new `.ts` file and apply the
  fix. Import the file from `main.ts` yourself in that case.
- **Several controllers** share one service with a line for each. The service is named after the
  first; an action whose name is taken gets its HTTP method appended, such as `statusGet`.
- **The comment is completed:** the tag after `@`, and the controllers of the project after it,
  those of your own bundle first. Go to definition on a name opens the controller.
- **Your own code stays.** A method is generated when its comment names its route, such as
  `POST /api/_action/example/run`. All other methods, types and statements are kept. To write a
  generated method yourself, remove the route from its comment.
- Formatting does not count as a difference, so Prettier can run over the file.
- Without the comment, the service is yours and never reported.

Other editors need a client for `shopware.generateAdminApiService`, or can call
`shopware/admin/api-service/generate` (see [custom commands](../custom-commands.md)). AI agents
use `shopware_admin_api_service`.

### How types are derived

Each action becomes one method. Its types come from the controller alone:

| Source in PHP | Generated type |
|---|---|
| Path placeholders | One `string` parameter each |
| `#[MapRequestPayload]`, `#[MapQueryString]` class | Its constructor parameters and public properties, named after the class |
| `$request->request->get('key')`, `$data->getInt('key')` and other reads of a `Request`, `RequestDataBag` or `QueryDataBag` | One key each, typed by the getter or a cast. Required unless read with a default, tested with `has()` or read as a boolean |
| A request or bag passed on to another call, a key that is not a literal, a `Criteria` parameter | An open object: `Record<string, unknown>` or an index signature |
| `new JsonResponse($data)`, `$this->json($data)` | The inferred type of `$data`: array shapes, lists, structs, backed enums |
| An empty `Response`, `JsonResponse(null)` | `void` |
| `BinaryFileResponse`, `StreamedResponse` | `Blob`, requested with `responseType: 'blob'` |
| A response with a status of 400 or above | Left out: the request is rejected |
| Anything else | `unknown` |

A payload or query mapped with a resolver of its own
(`#[MapRequestPayload(resolver: …)]`) is an open object: the request need not
look like the class.

Reads in a service that receives the request are not followed.

## Checking API requests

The same knowledge checks the requests your Administration sends, for example in
`this.httpClient.post('/_action/…', payload, { params })`
([`shopware.admin.api_contract`](../inspections.md#shopwareadminapi_contract)).

| Code | Reported |
|---|---|
| `admin.api.request-unknown-key` | A key of the payload or of `params` the controller does not read |
| `admin.api.request-missing-key` | A key the controller reads without a default that a request with known keys leaves out |
| `admin.api.client-outdated` | A service with `@admin-api-client` that differs from its controller |
| `admin.api.client-controller` | An `@admin-api-client` that names no controller with Admin API actions |
| `admin.api.response-type` | A member of the declared `Promise<Name>` type the controller does not answer, or answers as another of `string`, `number`, `boolean` |

- The keys of a request are known for an object literal, a constant that holds one, and a
  parameter typed with a `type` or `interface` of the same file.
- A controller that takes any key is not checked.
- Quick fixes remove a member from a declared type, add a missing key to the type of the request
  and correct a primitive type.
- The controller is read as saved on disk.
