# Symfony

Everything here works in plain Symfony projects as well as in Shopware.

- [Services](#services)
- [Routes](#routes)
- [Configuration](#configuration)
- [Creating files](#creating-files)
- [Console commands](#console-commands)
- [Messenger and events](#messenger-and-events)
- [Validation](#validation)
- [Translations](#translations)
- [Environment variables](#environment-variables)
- [Assets](#assets)
- [HTTP client](#http-client)
- [Profiler](#profiler)
- [Search by name](#search-by-name)

Related pages: [Twig](twig.md), [Doctrine DBAL](dal.md#sql-queries) and the
[comparison with the PhpStorm Symfony plugin](../symfony-plugin-roadmap.md).

## Services

Service IDs, aliases, classes, tags and parameters complete in PHP, XML and YAML and lead to
their definition. The server reads definitions in all three formats, PSR-4 prototypes and the
compiled container.

**In configuration files:**

- options, tags and named constructor arguments complete, and so do methods in `calls`,
  factories and tag callbacks
- `!tagged_iterator`, `!php/const`, `!php/enum` and similar YAML tags complete, depending on
  your Symfony version
- inlay hints show which PHP parameter a positional argument fills

**In PHP:** the fluent configurator and array configuration, `ContainerInterface`,
`ParameterBagInterface`, and attributes such as `#[Autowire]`, `#[AutowireLocator]`,
`#[AutowireCallable]`, `#[AsDecorator]`, `#[AutoconfigureTag]` and `#[When]`.

**Code lenses** lead from a class to its definition, to what is autowired into it, and between
decorators, parents and children.

**Reported problems:**

- missing services, parameters, classes, methods, constants and enum cases
- a service of the wrong type for an argument, with compatible services as a fix
- a class that lacks the interface its tag requires, such as `twig.extension`
- an unknown named argument, and deprecated services

Missing services and parameters are judged only with a
[compiled container](../cli.md#preparing-the-project).

**Commands in VS Code:**

| Command | Does |
|---|---|
| **Symfony: Locate Service…** | Finds a service by ID or class, with its aliases, tags and decorators |
| **Symfony: Generate Service Definitions…** | Writes definitions for classes, in YAML, XML or PHP |

On a bundle class, a code action creates a compiler pass and registers it.

## Routes

Routes are read from PHP attributes, annotations, the fluent configurator, YAML, XML and
Symfony's route cache.

- **Names** complete in `generateUrl()`, `redirectToRoute()`, `path()`, `url()`, `seoUrl()` and
  `_route` comparisons, and lead to the controller. Hover and inlay hints show the path.
- **Parameters** complete. A missing or misspelled one is reported. Extra query parameters are
  fine.
- **URLs** work backwards: Go to Definition on `href="/account/login"` or `fetch('/api/…')`
  opens the controller. In `href` and `action`, completion inserts `path()`.
- **In `#[Route]`**, paths, names and requirements complete. Code actions add the attribute to a
  method, or a `Request` or `UserInterface` parameter.
- **Imports** of routing files complete and link in both directions, including `@Bundle` paths
  and patterns.

**Reported problems:** missing routes, deprecated controllers, and a name that is defined in
more than one project file (`symfony.route.redefined`). In that case the last one loaded wins.
Definitions in `vendor` and tests do not count, because overriding a bundle's route by name is
intended.

**Symfony: Browse Routes…** searches all routes by name, URL or controller.

## Configuration

The root keys of bundles complete in YAML and PHP configuration and lead to the
`getConfigTreeBuilder()` or `configure()` that defines them, also below `when@environment`. Paths in imports
complete, and Go to Definition opens the file.

The options below a root key work too, for Shopware, Symfony and every other installed bundle.
They are read from `getConfigTreeBuilder()` and from `AbstractBundle::configure()`, including the
files that it imports with `$definition->import()`. They work in:

- YAML files of a `config` directory
- PHP files of a `config` directory that return an array
- the arrays passed to `App::config()`, `$container->extension()`, `prependExtensionConfig()` and
  `loadFromExtension()` in any PHP file

In these places:

- **Option names** complete with their type, default and description. Options that are already
  set are left out, and deprecated ones come last.
- **Values** complete for options that are on or off or accept a fixed list, such as
  `shopware.webhook.failure_strategy`. For other options, the default is offered.
- **Go to Definition** opens the line that declares the option.
- **Hover** shows the description, default, accepted values and deprecation.

Config builder classes such as `FrameworkConfig`, whose methods Symfony has deprecated, are not
read.

`symfony.config.unknown` reports options that no installed bundle declares, for example
`shopware.cahce`. Symfony refuses to start with them. A quick fix offers the option with a
similar name. Nothing is reported where a bundle accepts any key or changes the keys with its
own code, or below array keys that PHP code computes.

`symfony.config.deprecated` reports options that a bundle has deprecated, such as
`shopware.cache.cache_compression`. It reads them from the `setDeprecated()` calls of the
installed bundles. A quick fix renames the option when its replacement stands beside it, or
removes the option when it no longer has an effect. In an extension that supports an older
Shopware version than the installed one, it is only a hint without a fix.

## Creating files

**Shopware: New File…** creates controllers, commands, Twig
extensions, compiler passes, tests, service files and Shopware files. In VS Code it is in the
command palette and the context menu of a folder.

You see a preview first. The namespace follows your `composer.json`, the code style follows
your Symfony and Twig versions, and existing files are never overwritten.

### Testing and CI for a plugin

**Plugin Skeleton** also writes `phpunit.xml.dist`, `tests/TestBootstrap.php` and the GitHub
workflow `.github/workflows/ci.yml`, unless you leave them out. **Testing and CI Setup** adds
them to an existing plugin. It writes only what is missing and lists what it left alone.

The workflow checks the code style, validates the plugin against the lowest and the highest
Shopware version it supports, and runs PHPUnit on the latest release of every minor version
that `composer.json` allows, from 6.5 to 6.7. In a new plugin the validation fails until you
add an icon and descriptions of the length the Shopware Store asks for.

- No workflow is added when the plugin has a `ci.yml`, another workflow that validates it, or
  GitLab or Bitbucket pipelines. The same goes for a plugin in `custom/static-plugins` without
  its own repository, because GitHub reads only the workflows at the root of a repository.
- The workflow does not run PHPUnit when another one does, or when its configuration is not in
  the root of the plugin.
- Linters get no configuration. shopware-cli brings its own, and a `phpstan.neon` in the
  plugin would replace it.

## Console commands

Code lenses run a command from its class. **Symfony: Run Console Command…** lists all commands
with their arguments and options. Set `shopwareLSP.phpExecutable` to use another PHP binary.

Command names, aliases and helpers complete. In an invokable command, code actions add input,
output and style parameters.

## Messenger and events

Messages are linked with their handlers in both directions: from `dispatch()` to the handler and
back. Attributes, service tags and the older `MessageSubscriberInterface` are supported. A
missing handler method is reported.

To see every listener of an event in its order, use
[run order](extension-points.md#run-order).

## Validation

Constraint options complete in attributes and arrays, and lead to the constraint. Messages are
connected to the `validators` translations, and code lenses link a constraint with its
validator.

## Translations

Keys, domains and placeholders complete in PHP and Twig, and missing ones are reported.
**Symfony: Extract Twig translation** on a text in a template moves it into a YAML or XLIFF catalog. You choose the key,
domain and languages.

For Shopware's JSON snippets, see
[Snippets](snippets-and-config.md#snippets).

## Environment variables

`%env(…)%`, `env()` and `#[Autowire(env: …)]` complete the variables from `.env` files,
Dockerfiles and Compose files, also behind processors such as `resolve:int:`. Go to Definition
shows every declaration. Hover hides values that look like secrets.

## Assets

`asset()`, `importmap()`, Encore and Vite functions, and the paths in `<link>`, `<script>` and
`<img>` complete, navigate and are checked. The server reads public files, manifests,
`importmap.php`, `vite.config.js` or `.ts`, Symfony's asset packages, Shopware's `@Bundle`
packages and older Assetic blocks. In HTML attributes, completion inserts `asset()`.

## HTTP client

The options of `request()` and `withOptions()` complete, with hover and navigation.

## Profiler

**Symfony: Browse Profiler Requests…** lists recent requests from the local profiler cache, with
their route, controller, templates, components and mails.

## Search by name

The symbol search of your editor also finds services, parameters, routes and URLs, commands,
templates, blocks, macros, components and translation keys.
