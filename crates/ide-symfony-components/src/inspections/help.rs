//! What to do about Symfony component diagnostics; see [`swlsp_lsp::RuleHelp`].

use swlsp_lsp::RuleHelp;

const fn help(
    code: &'static str,
    fix: &'static str,
    exceptions: &'static str,
    opt_out: &'static str,
) -> RuleHelp {
    RuleHelp {
        code,
        fix,
        exceptions,
        opt_out,
    }
}

pub(crate) const COMPONENTS: &[RuleHelp] = &[
    help(
        "symfony.asset.missing",
        "Correct the path to an asset that exists; a quick fix offers close names.",
        "Paths built at runtime, URLs, and raw HTML paths with no close indexed asset (they \
         may be served by a dev server) are not reported.",
        "",
    ),
    help(
        "symfony.asset.package.missing",
        "Use an asset package configured under framework.assets.packages; a quick fix \
         offers close names.",
        "",
        "",
    ),
    help(
        "symfony.asset_mapper.entrypoint.missing",
        "Use an importmap entry marked entrypoint: true, or mark the entry as an entrypoint \
         in importmap.php.",
        "",
        "",
    ),
    help(
        "symfony.encore.entry.missing",
        "Use an entry name webpack.config.js adds with addEntry(); a quick fix offers close names.",
        "",
        "",
    ),
    help(
        "symfony.vite.entry.missing",
        "Use an entry name the Vite configuration declares; a quick fix offers close names.",
        "",
        "",
    ),
    help(
        "symfony.event.name_literal",
        "Name the event by its constant, such as KernelEvents::REQUEST, or by its class \
         with ::class; a quick fix replaces the string and imports the class.",
        "Reported in getSubscribedEvents() and #[AsEventListener] for a name that is the \
         value of a string constant of a class named …Events or …Event, or the name of an \
         existing class. A name several such classes hold is left alone, unless exactly \
         one of them is an …Events class.",
        "",
    ),
    help(
        "symfony.doctrine.table.missing",
        "Correct the table name; a quick fix offers the close name.",
        "Reported only for a name close to a table an entity definition declares; other \
         tables (migrations, third-party tables) are not known and not reported.",
        "",
    ),
    help(
        "symfony.doctrine.column.missing",
        "Correct the column name to a storage name of the entity's fields; a quick fix \
         offers the close name.",
        "Reported only for a name close to a known column of a known table.",
        "",
    ),
    help(
        "symfony.doctrine.type_class.missing",
        "Register an existing class that extends Doctrine\\DBAL\\Types\\Type; a quick fix \
         offers known type classes.",
        "",
        "",
    ),
    help(
        "symfony.doctrine.type_class.invalid",
        "Make the class extend Doctrine\\DBAL\\Types\\Type, or register one that does.",
        "",
        "",
    ),
    help(
        "symfony.event.missing",
        "Check the event name: nothing listens to it. A quick fix offers names that have \
         listeners. An event dispatched for other extensions to use needs no listener.",
        "Only dispatch sites are checked, and only once the project has listeners indexed.",
        "",
    ),
    help(
        "symfony.event.listener_method.missing",
        "Add the method to the listener class or correct its name; quick fixes create the \
         method or offer close names.",
        "",
        "",
    ),
    help(
        "symfony.messenger.message.missing",
        "Name an existing message class in `handles`; a quick fix offers close names.",
        "",
        "",
    ),
    help(
        "symfony.messenger.handler_method.missing",
        "Name a public method of the handler class; a quick fix offers close names.",
        "",
        "",
    ),
    help(
        "symfony.serializer.class.missing",
        "Pass an existing class name, preferably as Foo::class; a quick fix offers close names.",
        "Only string class names are checked.",
        "",
    ),
    help(
        "symfony.validation.option.missing",
        "Use an option the constraint declares; a quick fix offers them.",
        "Only the array form new Constraint([...]) is checked.",
        "",
    ),
];
