# Formatting

Format a file or a selection in your editor, or a whole project with
[`shopware-lsp format`](../cli.md#formatting).

| Language | Style |
|---|---|
| [PHP](#php) | [PER Coding Style 2.0](https://www.php-fig.org/per/coding-style/) |
| [Twig](#twig) | Shopware's block conventions |
| [JSON, JavaScript, TypeScript, CSS, SCSS](#json-javascript-typescript-css-and-scss) | Shopware's Prettier configuration, applied by [Biome](https://biomejs.dev) |

A file with syntax errors is left as it is. The PHP formatter also checks that every result
still holds the tokens and comments of the source.

## PHP

### Options

```yaml
# .config/shopware-lsp.yaml
php:
  declareOnOpeningTag: true   # keep <?php declare(strict_types=1); on one line
  lineWidth: 120              # split longer lines, default 80
```

The indentation is always four spaces, as the style requires. The editor's tab settings do
not apply.

### Layout

- One empty line between the header blocks of a file, and one statement per line.
- Braces of classes and functions on their own line, braces of control structures on the
  same line, and `{}` for an empty body.
- Spaces around binary and ternary operators and after casts, none after unary operators.
- `fn(` and `function (`. Attributes go above what they describe.

### Long lines and lists

- A list of arguments, parameters, array items or grouped imports stays on one line. When
  you split it, it gets one item per line and a trailing comma. One argument over several
  lines, such as a closure, does not split its list.
- `match` arms always stand one per line.
- A condition over several lines stands between `(` and `) {` on lines of its own. Its
  boolean operators are all at the beginning or all at the end of the lines.
- A chain over several lines starts its first call on a new line.
- Heredocs start on the line of their statement, with their lines indented once past it.
- Lines over `lineWidth` are split at the outermost place that allows it. A line without
  such a place, such as one long string, a comment or a long import, stays as it is.
  Shorter lines keep their breaks.

### Changes to the code

These never change what the code does:

- lower-case keywords, native types, `true`, `false` and `null`
- short casts such as `(int)`, `elseif`, and `[…]` instead of `array(…)`
- braces around every body, and `new Foo()` with parentheses. `new class` and `#[Attr]` lose
  empty ones, and `new class ($a)` has a space
- a visibility on every method, property and constant, and modifiers in order
- one trait, property and import per statement, with imports ordered by classes, functions
  and constants and without a leading backslash
- attributes that span lines in a block each
- no closing `?>`

### What it leaves alone

- Names, one class per file, compound namespaces, `// no break` comments, the order of
  parameters with defaults, and heredoc that could be nowdoc.
- The lines and indentation of templates, which mix markup and PHP. Only the spaces inside
  each line are set and keywords lower-cased.
- The interpreter line of a script (`#!/usr/bin/env php`), `$$name` and `${'name'}`.

### Formatting a selection

The selected lines change and the others stay. When a change cannot stand alone, such as
braces around a body, the whole construct is changed.

[How the formatter works](../internals/php-formatter.md) is documented for contributors.

## Twig

The indentation follows your editor's tab settings. Storefront and other templates indent the
content of blocks. Templates below `Resources/app/administration` keep Shopware's flat
blocks.

Whitespace controls (`-` and `~`), comments and the content of `pre` and `textarea` are
kept, and so are app script tags such as `foreach` and `return`. The last line break is kept,
and added when your editor asks for it.

## JSON, JavaScript, TypeScript, CSS and SCSS

The indentation follows your editor's tab settings. The rest follows Shopware's Prettier
configuration: a line width of 125, single quotes in scripts and styles, and trailing commas.

JSON objects and arrays get one member per line, the way Composer and npm write them.
Comments and trailing commas are accepted in every JSON file.

Supported extensions: `.json`, `.js`, `.mjs`, `.cjs`, `.jsx`, `.ts`, `.mts`, `.cts`, `.tsx`,
`.css` and `.scss`.
