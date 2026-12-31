# AI agents (MCP)

Give your coding agent the project knowledge you have in the editor. The server
speaks the [Model Context Protocol](https://modelcontextprotocol.io) and offers
diagnostics, navigation, code actions and generators as tools.

- [Setup](#setup)
- [Tools](#tools)
- [Checking changes](#checking-changes)
- [Skills and prompts](#skills-and-prompts)
- [Generating code](#generating-code)
- [Creating and changing entities](#creating-and-changing-entities)
- [Limiting what an agent can do](#limiting-what-an-agent-can-do)
- [Good to know](#good-to-know)

## Setup

**VS Code** and **Zed** register the server for you.

For any other client, add the [installed binary](installation.md#other-editors) to its
MCP configuration:

```json
{
  "mcpServers": {
    "shopware": {
      "command": "/absolute/path/to/shopware-lsp",
      "args": ["--root", "/absolute/path/to/project", "mcp"]
    }
  }
}
```

If no tools appear, the directory is probably not a Shopware or Symfony project, or its
configuration is invalid. The server then starts without tools and gives the reason in
its instructions and on standard error (`Shopware MCP inactive: …`).

## Tools

### Understanding the project

| Tool | Answers |
|---|---|
| `shopware_check_changes` | [What did my changes break?](#checking-changes) |
| `shopware_diagnostics` | What is wrong in this file or directory? |
| `shopware_explain_diagnostic` | What does this code mean, and how do I fix or silence it? |
| `shopware_hover` | What is this? |
| `shopware_definition`, `shopware_type_definition`, `shopware_declaration` | Where is it defined? |
| `shopware_references` | Where is it used? |
| `shopware_workspace_symbols` | Where is the thing with this name? |
| `shopware_extension_points` | [How do I change this](features/extension-points.md) route, service or class? |
| `shopware_run_order` | [What runs here, and in what order?](features/extension-points.md#run-order) |
| `shopware_dal_entities` | Which fields and associations does this entity have? |
| `shopware_admin_components` | Which Administration components are there? |
| `shopware_admin_component` | Which props, events, slots and blocks does this component have? |

### Changing the project

| Tool | Does |
|---|---|
| `shopware_code_actions`, `shopware_apply_code_action` | List quick fixes and refactorings, and apply one by its exact title |
| `shopware_scaffold_catalog`, `shopware_scaffold` | List generators, and preview or write their files |
| `shopware_admin_api_service` | Generates a typed Administration service for a PHP controller |
| `shopware_admin_module` | Generates Administration modules for entities |
| `shopware_entity_schema_write` | Creates and changes DAL entities with their migrations |
| `shopware_entity_schema_field_types` | Lists the field types for that |
| `shopware_entity_schema_reconcile` | Resolves diverged schema snapshots, for example after merging branches |

Reading and previewing never changes a file. Generators show a diff until they are
called with `write: true`.

### Details worth knowing

- **Entities.** `shopware_dal_entities` includes the fields that extensions add. With
  `associationPath` it follows associations first: `order` with `lineItems.product`
  describes `product`.
- **Components.** `shopware_admin_component` returns the contract after parents, mixins
  and overrides. Pass `sections` to also get `methods`, `computed`, `data` or `inject`.
- **Resources.** The component data is also available as Markdown under
  `shopware-admin://components` and `shopware-admin://component/{name}`.
- **Hints.** `shopware_diagnostics` uses the project's severity. Request
  `severity: hint` to see hints too.

## Checking changes

`shopware_check_changes` is the check for the end of a task. The server asks agents to
call it before they finish, in any client. It needs no arguments: it takes every file
that differs from the last commit, new files included, and also looks at the files that
refer to what changed. It finds, for example:

- the template that still passes a renamed property to an Administration component,
- the class that still calls a removed method,
- the page that links to a renamed route or includes a deleted template,
- the [generated API service](features/administration.md#keeping-a-service-in-step-with-its-controller)
  that lacks a new action of its controller.

The answer only lists problems the changes caused. `fixes` has the titles of their quick
fixes for `shopware_apply_code_action`. Other problems in the same files are counted in
`earlierProblems`, and `shopware_diagnostics` lists them.

| Argument | Use |
|---|---|
| `path` | Only the changes in one directory, such as a plugin. Without it, plugins below `custom/` with a repository of their own are included |
| `base` | Compare with another revision. `main` also checks the commits of the current branch |
| `severity`, `maxResults` | As in `shopware_diagnostics` |

Good to know:

- In a changed file, a problem is new when the file did not have it before. In other
  files, it has to mention something that changed. A problem that names neither is
  counted as an earlier one.
- A name that is in more than 60 files, such as `title`, is not followed. `notes` says
  which names these are.
- The project needs git. Without it, use `shopware_diagnostics`.

## Skills and prompts

The server ships guides that an agent can follow. Clients that support the
[MCP Skills extension](https://skills.extensions.modelcontextprotocol.io/specification/beta/skills)
find them on their own. In others, open a resource such as
`skill://shopware-store-review/SKILL.md`.

**Store reviews.** Give the agent a ZIP or a checkout and ask:

> Use `shopware-store-review` for an initial review of `custom/plugins/Example`. Rank
> confirmed findings, separate recommendations and list what still needs a running
> shop.

There are [more review skills](store-review-rules.md#review-skills) for releases, data
access, security, carts and other topics.

**Replacing route decorators.** Core Store API routes publish events that a subscriber
can use instead of decorating the route. The `shopware-route-decorator-migration` prompt
moves the decorators of a plugin to subscribers where that keeps the behavior, and lists
the others with the reason. Start it from your client's prompt or slash command menu,
optionally with the `path` of one plugin, or ask for it in your own words.

## Generating code

`shopware_scaffold` offers the same generators as **Shopware: New File…** in VS Code. For
most plugin files, the plugin directory is enough. The server puts a migration into
`src/Migration`, and an Administration component below
`src/Resources/app/administration/src`.

`test-setup` adds [PHPUnit and a GitHub workflow](features/symfony.md#testing-and-ci-for-a-plugin)
to an existing plugin and needs no name. A new plugin has both, unless the option `testSetup` is
`false`.

### Showing an entity to customers

Two generators take a plugin directory and an entity name:

- `store-api-route` writes a list and a detail route with their abstract classes and
  responses. It adds them to `routes.yaml` when no route configuration covers them.
- `storefront-page` writes a controller, page loaders, events, templates and snippets
  for a list and a detail page. It also writes the routes when they are missing, and
  adds `shopware/storefront` to `composer.json`.

The generated code only shows what customers may see:

- A record appears while its flags are true (`active`, `approved`, `enabled`,
  `published`, `status`, `visible`) and today lies in its period (such as
  `publishedAt`, `validFrom` and `validUntil`). Its to-many associations are filtered in
  the same way.
- An entity that belongs to a customer, directly or through an order or another entity of
  the plugin, needs a login and only returns that customer's records.
- Pages print the fields with the `ApiAware` flag.

`notes` in the answer list what is left to decide, such as other flags, fields without
`ApiAware` and associations that are not shown.

### Administration modules

`shopware_admin_module` takes a plugin directory and entity names. It adds the entities to
`admin-modules.yaml` and [generates their modules](admin-modules.md). Without entities it
regenerates what the file describes.

`shopware_admin_api_service` takes a PHP controller and generates its
[typed API service](features/administration.md#generating-api-services), or adds missing
actions. A service it generated is
[updated](features/administration.md#keeping-a-service-in-step-with-its-controller) after the
controller changed. `method` selects one action.

## Creating and changing entities

`shopware_entity_schema_write` creates, changes and extends one or more entities in one
call. In the editor, use the [entity designer](features/dal.md#entity-designer).

### New entities

Name the class and the fields. A relation names its target entity.

```json
{
  "directory": "custom/plugins/AcmeBlog",
  "entities": [
    {
      "className": "BlogPost",
      "entityName": "acme_blog_post",
      "fields": [
        { "kind": "string", "propertyName": "title", "translated": true, "required": true },
        { "kind": "many-to-one", "propertyName": "cover", "targetEntityName": "media" },
        { "kind": "many-to-many", "propertyName": "products", "targetEntityName": "product" },
        { "kind": "one-to-many", "propertyName": "comments", "targetEntityName": "acme_blog_comment" }
      ]
    },
    {
      "className": "BlogComment",
      "entityName": "acme_blog_comment",
      "fields": [
        { "kind": "many-to-one", "propertyName": "post", "targetEntityName": "acme_blog_post", "required": true },
        { "kind": "long-text", "propertyName": "content" }
      ]
    }
  ]
}
```

- The server adds the rest: the directory (`src/Content/<className>`), the `id` field,
  columns, version fields, mapping definitions and the migration. It never changes a value
  you set.
- The order of the entities does not matter.
- When one entity is refused, no file changes. The error names the entity, the field and
  the reason.
- Entities outside the plugin get their side of an association through one
  `BulkEntityExtension` in `src/Extension`. Plugins that support Shopware before 6.6.10
  get one `EntityExtension` for each entity. An entity of the plugin is not changed for
  this. `notes` names each one that lacks its side.

`shopware_entity_schema_field_types` lists every `kind`. With an exact ID, such as
`specialized:EmailField`, it returns a template with all options.

### Changing entities

Entities are found by `entityName` and fields by `propertyName`. Send only what changes.

```json
{
  "directory": "custom/plugins/AcmeBlog",
  "entities": [
    {
      "entityName": "acme_blog_post",
      "fields": [
        { "kind": "int", "propertyName": "readingTime" },
        { "propertyName": "teaser", "required": true, "migrationDefault": "''" },
        { "propertyName": "cover", "renameTo": "image" }
      ],
      "removeFields": ["subtitle"]
    },
    {
      "entityName": "product",
      "fields": [
        { "kind": "many-to-one", "propertyName": "acmeMainPost", "targetEntityName": "acme_blog_post" }
      ]
    }
  ]
}
```

- `renameTo` renames the property. When the column follows its name, the column is renamed
  with its data. Associations in the plugin that point to it are changed too.
- `removeFields` and `removeIndexes` remove. An index you pass replaces the one of the same
  name.
- An entity outside the plugin, such as `product`, gets its fields through an extension
  class.
- The answer contains the diff of every changed class and the migration.

Two situations need a decision from you:

| Situation | Refused until the call says |
|---|---|
| Data would be lost: a dropped column or table, a narrower type, another primary key | `allowDestructive: true` |
| A definition was changed by hand since the last schema snapshot | `driftDecision: migrate` to put the change into the migration, or `adopt` when the database already has it |

An entity without any change in the call is enough to resolve the second one.

> [!NOTE]
> The tools `shopware_entity_schema_bootstrap`, `_search`, `_load`, `_preview` and
> `_apply` of version 0.4.0 are gone. Existing configurations may still name them.
> `shopware_entity_schema_apply: false` turns `shopware_entity_schema_write` off.

## Limiting what an agent can do

Turn single tools off for everyone in `.config/shopware-lsp.yaml`:

```yaml
mcp:
  tools:
    shopware_apply_code_action: false
    shopware_entity_schema_write: false
```

In VS Code, `shopwareLSP.mcp.tools` does the same for you alone, and
`shopwareLSP.mcp.enabled: false` hides the server for a workspace folder.

Turning a tool off also turns its resources off. Some tools need a
[domain](configuration.md#features-and-domains): the component tools
`administration`, `shopware_dal_entities` `shopware.dal`, and the extension point and run
order tools `symfony.services`.

## Good to know

- The first call that needs the index builds it, which can take a while in a large
  project. Later calls reuse it, and files that a tool writes are indexed before it
  answers.
- Paths may be absolute or relative to the project. Lines and columns start at 1.
- Edits outside the project are rejected.
