# SCSS and themes

The server understands the variables, mixins, functions and imports of your stylesheets,
and the fields of `theme.json`. It works in `.scss` files and in the style sections of
`.vue` files.

- [At a glance](#at-a-glance)
- [Theme configuration](#theme-configuration)
- [Variables](#variables)
- [Moving variables to theme.json](#moving-variables-to-themejson)
- [Imports](#imports)
- [Mixins and functions](#mixins-and-functions)
- [@extend](#extend)
- [Rename](#rename)
- [Semantic highlighting](#semantic-highlighting)

## At a glance

| | Completion | Hover | Definition and references | Diagnostics | Rename |
|---|---|---|---|---|---|
| Variables | yes | every value and its file | yes | unknown variable | yes |
| Mixins | yes, with arguments | parameters and comment | yes | unknown mixin, wrong arguments | yes |
| Functions | yes, with arguments | parameters and comment | yes | wrong arguments | yes |
| Imports | paths | | definition | missing file, extension in the path | |
| `@extend` | classes and placeholders | | yes | missing class | |
| Feature flags | yes | | definition | | |

Administration and Storefront styles are kept apart. A `@use` namespace limits a name to
its module. Names inside the interpolation of a string (`"#{$name}"`) work too.

## Theme configuration

Fields of a `theme.json` are available as `$variables` in SCSS, and in Twig through
`theme_config()`. Both offer completion and Go to Definition. Find References on a field in
`theme.json` shows the styles that use it.

### Labels and help texts

Shopware 6.8 no longer shows `label` and `helpText` from `theme.json`. They are reported as
`shopware.theme.deprecated-text`. The quick fix moves all of them into the theme's
Administration snippet files. The result is the same as that of
`bin/console theme:migrate-translations <theme> --strip`, but you need no running shop.
The formatting of `theme.json` is kept. Nothing is reported while your theme supports a
version older than 6.7.1.

## Variables

**Completion** after `$` offers the variables of your workspace, Bootstrap's included, with
their values, and the parameters and local variables in scope.

**Hover** shows every declared value and its file. When a value only names another variable,
it is followed to the end.

**Color swatches** appear at every use of a variable that holds a color:

- `theme.json` fields and variables that get their color from other variables count too.
- Colors computed with Bootstrap's `tint-color()`, `shade-color()` and `shift-color()`, or
  with Sass functions such as `rgba()`, `mix()`, `lighten()` and `darken()`, are calculated,
  unless your project defines a function of that name.
- The closest declaration counts: the same stylesheet, then the same theme, then the project
  without the themes yours does not build on. When these disagree, there is no swatch.
- The color picker edits a color where it is written. It does not change a variable's use.

## Moving variables to theme.json

These actions work in an extension that has a `Resources/theme.json`.

| Action | Offered on | Type of the new field |
|---|---|---|
| **Shopware: Add $name to theme.json** | A variable that nothing defines (`scss.variable.unknown`) | `color` or `fontFamily` when the name or the property says so, otherwise `text` |
| **Shopware: Move $name to theme.json** | A declaration at the top level of a stylesheet | `color` for a color, `number` for a whole number, `fontFamily` for a list of fonts, otherwise `text` |

*Add* leaves the value empty for you to fill in. Sass leaves a property with an empty
variable out of the CSS. *Move* takes over the value and removes the declaration, because
that would overrule the value set in the shop.

The new field follows the last one of the same type, with the same tab, block and section.
It gets a label if the theme writes labels.

Shopware writes the fields in front of all styles. So a variable is only moved when it means
the same there. It is not moved when:

- its value reads another variable, calls a function that is not one of CSS, is a map, or
  is `true`, `false` or `null`
- the theme declares the variable more than once
- the Storefront or Bootstrap has a variable of that name, unless the declaration is in the
  theme's `overrides.scss`

## Imports

Path completion and Go to Definition work in `@import`, `@use`, `@forward` and
`meta.load-css`. A path that leads to no file is reported (`scss.import.missing`), unless it
can belong to a package that is not installed.

Partials, omitted extensions and index files are found as in Sass, and packages in
`node_modules`. `~scss/` leads to the Administration's shared styles. Other `~` aliases come
from the `resolve` entries in the `theme.json` of your extension and the Storefront.

## Mixins and functions

Completion inserts the required arguments as placeholders, and signature help shows the
current one. A missing or unknown argument is reported.

- An `@include` of a mixin that does not exist is reported.
- An unknown function is not reported, because Sass writes its call to the CSS.
- A function named like one of CSS or Sass, such as `scale`, is only checked in the file
  that defines it.

## @extend

Completion offers the classes and placeholders (`%name`) that a stylesheet can use.

Go to Definition opens the rule that styles the class. A class that is generated in a loop
leads to its selector: `.col-12` leads to `.col#{$infix}-#{$i}`.

Sass stops the build for a class that no stylesheet declares, so it is reported
(`scss.extend.missing`). Add `!optional` when it may be missing. A name that some generated
class can match is not reported: `.btn-primry` fits `.btn-#{$color}`.

## Rename

Rename changes a variable, parameter, mixin or function in every stylesheet that can use it,
unsaved changes included. Names interpolated into a string or a `/* */` comment and those passed to `mixin-exists()`, `get-function()` and
similar functions follow. Plain mentions in comments do not. Each changed
stylesheet is read again to make sure that every name in it still means the
same. A parameter is renamed together with the named arguments of its calls.

A rename is refused, with the reason, when:

- an installed package (below `vendor` or `node_modules`) declares the name, or
  uses it in the Storefront. A theme that sets `$primary` cannot rename it.
- the variable is a field of a `theme.json`: shops save their settings under the
  field's name
- the new name is already used, or a local variable of that name would take over
- a function has the same name as one of CSS or Sass, or is passed by name to
  another one (`map-loop($map, name)`)
- calls name a parameter of a mixin or function that has several definitions
- a `@forward` rule lists the mixin or function

Names that PHP or the `<css>` element of a `config.xml` gives to the theme
compiler, and prefixes added with `@forward … as`, are not followed. Shopware's
own use of a variable is only known when its styles are in the workspace.

## Semantic highlighting

Colors show what a name stands for. Names without a token keep the color of the syntax
highlighting.

| Name | Token |
| --- | --- |
| Parameter, and the named argument of a call | `parameter` |
| Local variable, loop variables included | `variable.local` |
| Field of a `theme.json` | `variable.themeConfig` |
| Variable of an installed package, such as Shopware or Bootstrap | `variable.defaultLibrary` |
| Mixin or function a stylesheet defines | `function` |
| Mixin or function of an installed package | `function.defaultLibrary` |

Definitions have the `declaration` modifier too. Your own global variables and
the functions of CSS and Sass, such as `calc()` or `darken()`, have no token.

In VS Code, parameters and local variables are italic, and fields of a
`theme.json` have the color of constants. The standard themes use one color for
all functions. Change any of this in the settings:

```json
"editor.semanticTokenColorCustomizations": {
  "rules": {
    "function:scss": { "bold": true },
    "*.defaultLibrary:scss": "#808080"
  }
}
```
