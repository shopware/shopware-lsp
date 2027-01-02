# Data Abstraction Layer

The server knows your entities, those of Shopware and the fields that extensions add. It
helps you query them, write them and create new ones.

- [Searching](#searching)
- [Writing](#writing)
- [Fields in the Administration](#fields-in-the-administration)
- [Entity designer](#entity-designer)
- [SQL queries](#sql-queries)

Twig app scripts have [the same features](app-scripts.md#searching-for-data).

## Searching

Field paths in a `Criteria` and its filters complete one segment at a time. Hover and Go to
Definition work on each segment.

```php
$criteria->addFilter(new EqualsFilter('manufacturer.name', $name));
$criteria->addAssociation('manufacturer.media');
$criteria->getAssociation('manufacturer')->addFields(['name']);
```

- `addAssociation`, `addAssociations` and `getAssociation` offer only associations.
- `EqualsFilter` and `EqualsAnyFilter` offer the values of enums, choices and booleans:
  `new EqualsFilter('aiOrigin', '')` offers `ai_generated` and `ai_modified`.

| Rule | Reports |
|---|---|
| `shopware.dal.unknown-field` | The first part of a path that does not exist |
| `shopware.dal.deprecated-field` | A field that Shopware will remove, with its replacement. Only a hint while your extension supports versions without the replacement |
| `shopware.dal.invalid-filter-choice` | A value that is not one of the field's choices |

**How the entity is found.** The server follows the criteria to the repository it is searched
on, in the same function. It reads the repository's type, such as
`EntityRepository<ProductCollection>`, or its service binding. A known prefix, such as
`product.name`, or a unique association works too. A variable name like `$productRepository`
helps completion, but never causes a warning. When the entity is unknown, completion searches
all of them.

Computed paths, runtime properties and keys inside JSON fields are skipped.

## Writing

Rows passed to `create()`, `upsert()` and `update()` of a repository are checked:

| Rule | Reports |
|---|---|
| `shopware.dal.missing-required-field` | A new record without its required fields |
| `shopware.dal.unknown-write-field` | A key the entity does not have. Shopware ignores it without an error |
| `shopware.dal.invalid-write-value` | A value of the wrong type, which Shopware rejects |
| `shopware.dal.invalid-write-choice` | A value that is not one of the field's enum values or strict choices |
| `shopware.dal.deprecated-write-field` | A field that Shopware will remove, with its replacement. Only a hint while your extension supports versions without the replacement |

```php
$taxRepository->create([['name' => $name]], $context);  // taxRate and position are missing

$propertyGroupRepository->upsert([[
    'id' => $id,
    'sorting_type' => 'numeric',   // unknown: did you mean 'sortingType'?
    'filterable' => 1,             // expects a boolean, got an integer
]], $context);
```

**Insert missing required fields** adds them. In VS Code, Tab moves through the values. Other
quick fixes correct a misspelled key or choice, convert a literal such as `1` to `true`, add
`->value` to an enum case, and rename a deprecated field.

- Rows in variables are skipped. Associated rows written in place are checked too, but not
  for required fields.
- Required fields are checked in `upsert()` only for rows without an ID, because one with an
  ID can be an update. Rows with spreads or computed keys are skipped.
- A value is reported only when every type it can have is wrong. Translated fields and fields
  with their own serializer, such as prices and dates, are not checked.
- Choices count only when Shopware enforces them. Constants and enum values are followed.
- Unknown names below `extensions` are not reported. They can belong to an extension that is
  not installed.

## The main delivery and transaction of an order

An order can have several deliveries and transactions. Since Shopware 6.7.1 it names the ones
to show, and Shopware 6.8 recommends reading those. `shopware.order.primary-reference` reports
code that takes the first or last entry instead, in PHP, Twig and the Administration:

| Instead of | Use |
|---|---|
| `order.deliveries.first`, `$order->getDeliveries()->first()` | `primaryOrderDelivery` |
| `order.transactions.last`, `$order->getTransactions()->last()` | `primaryOrderTransaction` |

A quick fix replaces the read. Load the association too, or the value stays empty:

```php
$criteria->addAssociation('primaryOrderTransaction.paymentMethod');
```

The first transaction is also reported, but without a fix. It is the oldest payment attempt,
so check which one your code needs. In an extension that supports versions before 6.7.1, the
rule is only a hint without a fix.

## Fields in the Administration

Repositories and criteria in JavaScript, TypeScript and Vue scripts work in the same way:

```js
const criteria = new Criteria()
    .addAssociation('manufacturer')
    .addFields('id', 'manufacturer.name');

return this.repositoryFactory.create('product').search(criteria);
```

Pass each field as its own argument to `addFields`, and call `addAssociation` once for each
path. Entity names complete in `repositoryFactory.create()` and `EntityDefinition.get()`, and
typos are reported.

Fields are checked when a repository receives the criteria in the same file. A criteria from
the component you override or extend (`this.$super('…')`) is followed too.

## Entity designer

**Shopware: New File…** → **DAL Entity / Mapping / Extensions** opens a visual designer for new
and existing entities of your plugin. One preview covers everything before it is written:

- the definition, entity and collection classes
- the service registration
- the migration
- a snapshot of the schema below `src/Resources/shopware-lsp/schema/`

Commit the snapshot. The designer compares against it to create the next migration.

AI agents can [do the same](../ai-agents.md#creating-and-changing-entities).

### What it can create

| Mode | Creates |
|---|---|
| Entity | A definition with its table |
| Mapping | A `MappingEntityDefinition` and its join table, without entity classes |
| Extension | An `EntityExtension` for one existing entity |
| Bulk extension | A `BulkEntityExtension` for several entities, with one migration |

Supported fields and options:

- scalar, enum (Shopware 6.6.10 and later), JSON, list, object and blob fields
- to-one and to-many associations, reference versions and delete behavior
- parent and child hierarchies, and inheritance
- translated fields, with the whole translation definition and table
- indexes, composite primary keys and version-aware entities
- flags such as `ApiAware`, `WriteProtected` and search ranking

Extensions follow Shopware's rules: they can add associations, reference versions, runtime
fields and foreign keys that belong to an association. Runtime fields and pure associations
need no migration.

### Existing code and data

- **Your code is kept.** Custom methods stay, and expressions the designer does not
  understand are locked and preserved. When a managed accessor was customized, the rewrite
  stops.
- **Data loss needs a confirmation.** Dropped columns and narrower types run in
  `MigrationStep::update()`. `updateDestructive()` is not used.
- **New required columns** ask for a value for existing rows.
- **Renames** keep the data. When a change could be a rename or a new column, the designer
  asks.
- **Manual changes** to a definition since the last snapshot are detected. You choose whether
  the migration includes them or the database already has them.
- **Branches** with diverged snapshots are reconciled in the designer.
- Drafts survive a reload of the window.

The same snapshot checks run in `shopware-lsp check`.

Not supported: definitions generated from PHP attributes, `SerializedField` in attributes,
custom entities from templates, and derived sales channel definitions.

### Administration modules

Describe a module in three lines of YAML and get a list page, a detail page, roles and
snippets. See [Generated Administration modules](../admin-modules.md).

## SQL queries

Doctrine DBAL queries know the tables of your entities. Tables, columns and join aliases
complete in the QueryBuilder and Connection, hover shows them, and typos are reported with a
fix. An unknown table without a similar name is left alone.

Custom DBAL types, from classes, DoctrineBundle configuration or runtime registration, are
linked with their classes. Doctrine ORM and ODM mappings are not supported.
