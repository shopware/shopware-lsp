# Custom commands

The server adds its own requests to the Language Server Protocol, such as
`shopware/run-order/get`. This page is for people who integrate an editor or write a
script. To set up an editor, see [Installation](installation.md#other-editors).

- [Calling a command](#calling-a-command)
- [Discovery](#discovery): `shopware/integration/catalog`, `shopware/commands`
- [Index and cache](#index-and-cache): `shopware/forceReindex`, `shopware/cache/list`, `shopware/cache/clear`
- [Extensions](#extensions): `shopware/extension/all`, `shopware/extension-points/get`, `shopware/run-order/get`
- [Snippets](#snippets): `shopware/snippet/storefront/getPossibleSnippetFiles`, `shopware/snippet/storefront/create`, `shopware/snippet/storefront/all`, `shopware/snippet/admin/getPossibleSnippetFiles`, `shopware/snippet/admin/create`, `shopware/snippet/admin/all`
- [Twig](#twig): `shopware/twig/extendBlock`
- [Administration](#administration): `shopware/admin/api-service/generate`, `shopware/admin/components/list`, `shopware/admin/components/get`, `shopware/admin/module/describe`, `shopware/admin/module/generate`
- [Entities](#entities): `shopware/dal/entities/list`, `shopware/dal/entities/get`
- [Notifications](#notifications)

## Calling a command

- **From an editor:** use `workspace/executeCommand`, or send the method as a request.
- **From a terminal:** `shopware-lsp lsp execute` lists the commands and runs one.

Commands that change source files return a workspace edit. The server never writes the files
itself, so the client has to apply the edit.

### Declaring what your client supports

Some features need code in the editor, such as opening a list of references. A client can send
`initializationOptions.shopwareClient` with:

- the protocol version `1`
- the presentation profile `framework`, for editors that have their own PHP support
- the exact client commands it implements

The answer is in `capabilities.experimental.shopwareLSP`. A client that sends nothing gets the
`full` profile. The [PhpStorm integration guide](phpstorm-integration.md) describes this contract in
full.

## Discovery

### `shopware/integration/catalog`

- **Parameters:** none
- **Action:** Returns the protocol version, every client-side command the
  server may emit, and the authoritative Shopware/Symfony scaffold catalog.
- **Returns:** `{ protocolVersion, clientCommands, scaffolds }`. A scaffold without
  `namePlaceholder` takes no name.

### `shopware/commands`

- **Parameters:** none
- **Action:** Lists registered server-side `shopware/...` commands.
- **Returns:** sorted command IDs.

## Index and cache

### `shopware/forceReindex`

- **Parameters:** none
- **Action:** Forces a rebuild of all indexes by invoking `indexAll` with `forceReindex` set to `true`.
- **Returns:** `{ "message": "Force reindexing started" }`

### `shopware/cache/list`

- **Parameters:** none
- **Action:** Lists the workspace caches of this machine without opening them.
- **Returns:** `{ directory, caches }`; each cache has `path`, `root` (the project it belongs to, `null` when the cache does not record one), `state` (`current`, `outdated`, `projectGone`, `unknown`), `inUse`, `bytes`, `files`, `idleSeconds` and `stale`.

### `shopware/cache/clear`

- **Parameters:** `{ scope?: "stale" | "all", dryRun?: boolean }`; the scope defaults to `stale`.
- **Action:** Deletes the caches of other projects: the stale ones (the project is gone, or the cache is outdated or unidentified and was not written for a week) or all of them. A cache a workspace has open, including the server's own, is never deleted; `shopware/forceReindex` rebuilds the server's own cache in place.
- **Returns:** `{ cleared, inUse, freedBytes, dryRun }`, with `cleared` and `inUse` holding cache entries as in `shopware/cache/list`.

## Extensions

### `shopware/extension/all`

- **Parameters:** none
- **Action:** Returns all detected Shopware extensions via the `ExtensionIndexer`.
- **Returns:** array of objects with `Name`, `Type` and `Path` fields.

### `shopware/extension-points/get`

- **Parameters:** `{ "target": string }`: a route name, a route path, a service ID, a class or `Class::method`.
- **Action:** Finds the ways to change what the target does: the extensions and events its code publishes, and the type a decorator implements. Only registered when the `symfony.services` domain is enabled.
- **Returns:** `{ "target", "ways", "notes" }`, or `{ "error": string, "similar"?: string[] }` when the target is unknown or stands for several services. `target` has `className`, `fileUri`, `line` and, where they apply, `method`, `service` and `route`. A way has a `kind` (`extension`, `event` or `decorate`), `className`, `fileUri`, `line`, `publishedBy`, `publishedUri`, `publishedLine`, `eventName`, `parameters`, `resultType`, `decoratedBy`, `deprecated` and `scaffolds`; empty members are left out, lines are one-based. A scaffold has a `label` and a `detail` to show, and the `kind`, `name` and `options` of a `shopware/scaffold/create` request, which also needs a `directoryUri`. `notes` say what limits the answer.

The code action "Shopware: How do I change …?" runs the client command `shopware.showExtensionPoints` with the target and the URI of the document.

### `shopware/run-order/get`

- **Parameters:** `{ "target": string }`: an event name, an event class, a service tag, or a target of `shopware/extension-points/get`.
- **Action:** Finds what runs for the target and in which order: the listeners of an event, the services with a tag, and the decorators of a service. Only registered when the `symfony.services` domain is enabled.
- **Returns:** `{ "target", "chains", "notes" }`, or `{ "error": string, "similar"?: string[] }` when the target is unknown or stands for several services. `target` has a `kind` (`event`, `tag` or `service`), a `label` and, where they apply, `className`, `method`, `service` and `route`. A chain has a `kind` (`decoration`, `tag` or `event`), `name`, `title`, `entries` and `inactive`. The first entry runs first; in a decoration it is the outermost. An entry has `className`, `method`, `service`, `priority`, `prioritySource` (the configured priority when its value is only known at runtime; it counts as 0), `origin` (the extension or package), `own` (the class belongs to the user), `target` (the class is the one asked for), `orderUncertain` (an entry of another file has the same priority), `wraps` (the decorated services inside), `reason` (why an entry of `inactive` never runs: a listener of the user without effect, or a plugin that is not active), `fileUri`, `line`, `registeredUri` and `registeredLine`. Empty members are left out, lines are one-based. `notes` say what limits the answer.

The code action "Shopware: What runs for …, in what order?" runs the client command `shopware.showRunOrder` with the target and the URI of the document. Code lenses above classes and listener methods run it with the same arguments.

## Snippets

### `shopware/snippet/storefront/getPossibleSnippetFiles`

- **Parameters:** `{ "fileUri": string }`
- **Action:** Searches the snippet directory for JSON files or creates a default `storefront.en-GB.json` if none exist.
- **Returns:** `{ "paths": [ { "path": string, "name": string, "value": string } ] }`

### `shopware/snippet/storefront/create`

- **Parameters:**
  ```json
  {
    "fileUri": string,
    "snippetKey": string,
    "snippets": [ { "path": string, "name": string, "value": string } ]
  }
  ```
- **Action:** Builds the edit that adds the provided snippet value to the given JSON files.
- **Returns:** `{ "edit": WorkspaceEdit }`

### `shopware/snippet/storefront/all`

- **Parameters:** none
- **Action:** Collects all storefront snippet keys from the indexed snippet files.
- **Returns:** array of objects `{ key, text, file }` sorted alphabetically.

### `shopware/snippet/admin/getPossibleSnippetFiles`

- **Parameters:** `{ "fileUri": string }`
- **Action:** Searches the administration snippet directory for JSON files or creates a default structure if none exist.
- **Returns:** `{ "paths": [ { "path": string, "name": string, "value": string } ] }`

### `shopware/snippet/admin/create`

- **Parameters:**
  ```json
  {
    "fileUri": string,
    "snippetKey": string,
    "snippets": [ { "path": string, "name": string, "value": string } ]
  }
  ```
- **Action:** Builds the edit that adds the provided snippet value to the given admin JSON files.
- **Returns:** `{ "edit": WorkspaceEdit }`

### `shopware/snippet/admin/all`

- **Parameters:** none
- **Action:** Collects all admin snippet keys from the indexed snippet files.
- **Returns:** array of objects `{ key, text, file }` sorted alphabetically.

## Twig

### `shopware/twig/extendBlock`

- **Parameters:**
  ```json
  { "textUri": string, "blockName": string, "extension": string }
  ```
- **Action:** Builds the edit that creates or updates a Twig template in the selected extension so that it extends the given block, creating the file if necessary.
- **Returns:** on success `{ "uri": string, "line": number, "edit": WorkspaceEdit }`, where `uri` and `line` locate the block once the edit has been applied; otherwise an error object with `code` and `message`.

## Administration

### `shopware/admin/api-service/generate`

- **Parameters:**
  ```json
  { "uri": string, "className": string, "method": string }
  ```
  `uri` is the PHP controller; `className` selects one class of the file, by its short or fully qualified name, and may be empty. `method` is the PHP method of one action and may be empty; it only matters when a service exists.
- **Action:** Builds the edit that gives the Admin API actions of the controller a typed TypeScript API service. Without a service it creates one in the Administration of the bundle that owns the controller and imports it from the bundle's `main.ts` or `main.js` (creating `main.ts` when there is neither). A service exists when the file the generator would write is there (or the `.js` file of that name), or when a TypeScript or JavaScript `*.service.*` file of that Administration requests routes of the controller (the one that requests the most, TypeScript first). The command then adds one method for each action the service does not request yet, or for `method` alone, to the end of its class, and the types they need above the class; a JavaScript service gets the methods without types. Nothing the file holds is replaced. A service that names the controller in an `@admin-api-client` comment is brought up to date instead when `method` is empty: its generated methods and types are added, replaced and removed, and the rest of the file stays. It fails when the service requests every selected action or declares no class. The edit uses the unsaved content of open documents.
- **Returns:** `{ "edit": WorkspaceEdit, "primaryFileUri": string, "created": boolean, "methods": string[] }`: whether the service file is new, and the names of the service methods the edit adds or updates.

### `shopware/admin/components/list`

- **Parameters:**
  ```json
  { "search": string, "limit": number, "namesOnly": boolean }
  ```
  All are optional. A component matches when its name contains every word of `search`. A `limit` of 0 returns all matches. `namesOnly` returns only the names, which is cheap for the whole project.
- **Action:** Lists the registered Administration components, best match first. Components only test files register are left out. Only registered when the `administration` domain is enabled.
- **Returns:** `{ "total": number, "components": [{ "name", "extends"?, "deprecated"?, "fileUri"?, "props", "events", "slots", "overrides"? }] }`. `total` counts the matches beyond `limit` too; `props`, `events`, `slots` and `overrides` are numbers.

### `shopware/admin/components/get`

- **Parameters:** `{ "name": string }`, the exact registered name.
- **Action:** Resolves the effective contract of one Administration component: its parents, mixins and overrides applied.
- **Returns:** `{ "component": object | null, "similar": string[] }`. The component has `extends` (closest parent first), `mixins`, `definitionUri`, `templateUri`, `openRuntimeMembers`, `registrations`, `props`, `events`, `models`, `slots`, `blocks`, `methods`, `computed`, `data` and `inject`. An entry has a `fileUri` only when another file than the definition (or the template, for slots and blocks) declares it; its `line` is one-based. `component` is `null` for an unknown name, and `similar` then suggests others.

### `shopware/admin/module/describe`

- **Parameters:**
  ```json
  { "uri": string, "className": string }
  ```
  `uri` is the PHP file of an entity definition; `className` selects one class of the file, by its short or fully qualified name, and may be empty.
- **Action:** Builds the edit that adds the entity to the Administration module description of its plugin (`src/Resources/shopware-lsp/admin-modules.yaml`, see [generated Administration modules](admin-modules.md)). It creates the description when the plugin has none, and otherwise adds the module below `modules` with the indentation the file uses. The module is named after the entity (`acme_review` gives `acme-review`). It fails when the file declares no entity of a plugin, the entity name has no prefix, the entity has a module already, or the description cannot be decoded. The edit uses the unsaved content of an open description.
- **Returns:** `{ "edit": WorkspaceEdit, "primaryFileUri": string, "created": boolean, "module": string }`: the description, whether it is new, and the name of the module.

### `shopware/admin/module/generate`

- **Parameters:**
  ```json
  { "directoryUri": string, "entities": string[] }
  ```
  `directoryUri` is a plugin or any directory in it. `entities` may be empty.
- **Action:** Adds a module for every entity that has none to the description of the plugin, and builds the edit that generates every described module, as the quick fix of `shopware.admin_module.outdated` does. It fails when the description does not fit the entities; the message names the entities the plugin defines.
- **Returns:** `{ "edit": WorkspaceEdit | null, "primaryFileUri": string, "modules": string[], "notes"?: string[] }`: `null` when every module is up to date, the description, the names of all described modules, and the associations the pages leave out.

## Entities

### `shopware/dal/entities/list`

- **Parameters:** `{ "search": string, "limit": number }`, both optional. An entity matches when its name contains every word of `search`. A `limit` of 0 returns all matches.
- **Action:** Lists the indexed DAL entities, mappings and translations, best match first. Entities only tests define are left out. Only registered when the `shopware.dal` domain is enabled.
- **Returns:** `{ "total": number, "entities": [{ "name", "kind", "fileUri", "fields", "associations" }] }`. `total` counts the matches beyond `limit` too; `fields` and `associations` are numbers.

### `shopware/dal/entities/get`

- **Parameters:** `{ "entity": string, "path": string }`. `path` is optional: dot-separated associations to follow from the entity.
- **Action:** Describes the entity reached, with the associations entity extensions add. It uses the unsaved content of open definitions.
- **Returns:** `{ "entity": object | null, "error"?: string, "similar"?: string[] }`. The entity has `name`, `kind`, `definitionClass`, `entityClass`, `fileUri`, `line`, `otherDefinitions`, `versionAware`, `inheritanceAware`, `fields`, `associations` and `salesChannelFields`. An entry has an `extensionUri` only when an entity extension declares it; its `line` is one-based. For an unknown entity or path segment, `entity` is `null`, `error` says what failed and `similar` suggests names.

## Notifications

### `$/progress` (indexing)

For clients that advertise `window.workDoneProgress`, a full workspace scan
is a standard work-done progress: `begin`, then `report` values with the
files looked at (`"message": "1,200/40,721 files"`, `percentage`) a few times
per second, `"message": "finishing"` after the last file, and `end`.

### `shopware/indexingStarted`

Sent when the server begins indexing. No parameters are required.

### `shopware/indexingCompleted`

Sent when indexing finishes. Parameters:

```json
{ "message": string, "timeInSeconds": number }
```
