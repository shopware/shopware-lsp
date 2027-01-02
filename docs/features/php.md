# PHP

A complete PHP engine, tuned for Shopware and Symfony. It follows namespaces, inheritance,
traits, generics and PHPDoc, and infers types through your code.

- [What you get](#what-you-get)
- [Completion and imports](#completion-and-imports)
- [Inlay hints](#inlay-hints)
- [Refactoring](#refactoring)
- [Moving a class](#moving-a-class)
- [Generating code](#generating-code)
- [PHPUnit](#phpunit)
- [Diagnostics](#diagnostics)
- [Code inside strings](#code-inside-strings)

Related pages: [DAL fields and criteria](dal.md), [formatting](formatting.md#php) and
[PHP settings](../configuration.md#php).

> [!NOTE]
> PhpStorm has its own PHP support. There, the server adds only the Shopware and Symfony
> parts, and most of this page does not apply.

## What you get

| Feature | Notes |
|---|---|
| Completion, hover, signature help | With inferred types and PHPDoc |
| Go to Definition | A variable leads to its assignment |
| Go to Type Definition | The class of a variable, property or call. A union has several |
| Go to Declaration | The interface or abstract method that a method implements |
| Go to Implementation, type hierarchy | |
| Call hierarchy | Callers and callees. `new Child()` shows the constructor that runs. Calls in closures and dynamic calls are left out |
| Find References and Rename | Include Twig templates that use the member |
| Outline, folding, selection, highlighting | Work on unsaved files too |

The engine reads PHP 8 syntax up to 8.4, including property hooks. It understands generics
with bounds, array shapes, `class-string`, assertions and flow through conditions and loops.
The PHP version and extensions come from your `composer.json`.

## Completion and imports

Choosing a class adds its `use` statement. When the short name is taken, the full name is
written instead.

- **Import 'Vendor\Package\Order'** is a quick fix on an undefined class. It lists up to ten
  classes of that name, starting with those of the same package.
- Unused imports are shown as hints with a fix to remove them.
- **Organize Imports** removes unused imports and sorts the rest. Comments stay in place.

`#[` completes attributes that fit controllers, commands and Twig extensions.
`setStatusCode()` completes the `Response::HTTP_*` constants.

### Completion for your own parameters

Mark a parameter in PHPDoc, and callers get completion, navigation and typo fixes for the
string they pass:

| Mark | Completes |
|---|---|
| `#Service`, `#Parameter` | Services and container parameters |
| `#Route` | Route names |
| `#Template` | Twig templates |
| `#TranslationKey`, `#TranslationDomain` | Translations |
| `#Class`, `#Interface`, `#ClassInterface` | Class names |

## Inlay hints

| Hint | Example | Setting |
|---|---|---|
| Parameter names | `fill($items, 3)` shows `count:` before `3` | `features.phpParameterHints` |
| By-reference arguments | `&target:` before `$items` | `features.phpReferenceHints` |
| Types of callback parameters | `array_map(fn($n) => $n + 1, [1, 2])` shows `int` before `$n` | `features.phpClosureParameterHints` |

A variable with the same name as the parameter gets no name hint. `features.inlayHints` turns
off all of them.

## Refactoring

### Extract Variable

Replaces the selected expression with a new `$extracted` variable. Without a selection, it
takes the smallest expression at the cursor. Where moving it to its own line would change
when it runs, it is assigned in place: `($extracted = expression)`.

A second action replaces all equal occurrences, when that is safe.

### Extract Method and Extract Function

Moves the selected statements into a private method, or into a function outside of a class.
Parameters, by-reference parameters and return values are worked out for you. Loops,
conditions and early returns are supported. The new parameters have no types.

Rename the result afterwards. Neither action is offered when the result could behave
differently, for example with generators, `$$variables`, `try` regions or jumps out of an
outer loop. Extract Method is also not available in traits and anonymous classes.

### Simplifying a return

`$result = build(); return $result;` is shown as a hint (`php.uselessVariable`). The quick fix
returns the expression directly.

### Constants instead of literal values

`$response->getStatusCode() === 200` is shown as a hint (`php.useConstant`). The quick fix
writes `Response::HTTP_OK` and imports the class. `match`, `switch`, `in_array()` and PHPUnit's
`assertSame()` and `assertEquals()` are checked too.

HTTP status codes and request methods work without setup, for Symfony and PSR-7 classes. For
your own methods, name the constants in the PHPDoc:

```php
/** @return self::STATUS_* */
public function getStatus(): string
```

`expectedReturnValues()` in `.phpstorm.meta.php` and methods that return a constant directly
work as well. In assertions a directly returned constant is ignored, because there the literal
is what the test checks. Ranges such as `>= 400` are left alone.

## Moving a class

Move one PHP file in your editor, or use the command line:

```bash
shopware-lsp lsp move-class src/Order.php src/Domain/Purchase.php          # preview
shopware-lsp lsp move-class --write src/Order.php src/Domain/Purchase.php
```

This turns `App\Order` into `App\Domain\Purchase`. It updates the namespace, the class name,
imports, references and PHPDoc types.

**Check these yourself:** class names in strings, relative paths, Twig templates and service
configuration in XML or YAML.

The file must declare one class that matches its path, and both paths need a PSR-4 mapping in
a `composer.json`. Vendor files and moves of several files are skipped. When a move cannot be
planned, the command line stops. An editor may still move the file without updating
references. `features.fileRename` turns this off.

## Generating code

| Action | Where | Result |
|---|---|---|
| **Implement missing methods** | A class or enum that lacks interface or abstract methods | Methods that throw until you fill them in |
| **Add missing match arms** | A `match` on an enum | One throwing arm for each missing case |
| **Remove duplicate match arm** | A repeated literal or case | |

These are never applied by **Fix All** or `check --fix`.

New controllers, commands and other files come from
[scaffolds](symfony.md#creating-files).

## PHPUnit

**Between class and test.** The code lenses **Go to PHPUnit test** and **Go to tested class**
jump in both directions. Tests are found through `#[CoversClass]`, or by name and PSR-4
mapping: `src/Service/Cart.php` matches `tests/Service/CartTest.php`, also below `Unit` and
`Integration`.

**Creating a test.** When there is none, **Create PHPUnit test 'CartTest'** on the class name
creates one that is marked incomplete.

**Mocks.** `$mock->method('…')` completes the methods of the mocked class. Definition, hover,
references and rename work on the name.

**Data providers.** `#[DataProvider]`, `#[DataProviderExternal]` and `@dataProvider` lead to the
provider. A missing, non-public or wrongly non-static one is reported. Yielded data sets show
the parameter names of the test as hints.

The lenses need code lenses and the `shopware.openReferences` command in your editor.

## Diagnostics

The core rules report undefined symbols, wrong arguments and return types, visibility,
inheritance mistakes, missing implementations, duplicate declarations, deprecated code, and
syntax or extensions your PHP version lacks.

- `php.enumValue` reports a value that `from()` of an enum can never match. It leaves
  `tryFrom()` alone.
- `php.matchImpossible` knows that `match` compares strictly: `'1'` never matches an integer.
- An invokable Symfony command that does not return `int` is reported.

See [`php.semantic`](../inspections.md#phpsemantic) for every rule, and
[Diagnostics](../diagnostics.md) for ignoring them.

## Code inside strings

JSON, CSS selectors and XPath expressions in Symfony calls are highlighted and checked:
`JsonResponse::fromJsonString()` and `setJson()`, and `filter()`, `children()`, `filterXPath()`
and `evaluate()` of the DomCrawler.
