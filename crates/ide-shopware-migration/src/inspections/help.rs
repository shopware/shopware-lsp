//! Rule help for Shopware migration and criteria rules.

use swlsp_lsp::RuleHelp;

const ANNOUNCED_URL: &str = "https://github.com/shopware/shopware-lsp/blob/main/docs/shopware-rector-parity.md#announced-changes-bcchange-attributes";
const MIGRATION_URL: &str =
    "https://github.com/shopware/shopware-lsp/blob/main/docs/shopware-rector-parity.md";

const fn help(
    code: &'static str,
    fix: &'static str,
    exceptions: &'static str,
    opt_out: &'static str,
) -> RuleHelp {
    RuleHelp::new(code, fix)
        .exceptions(exceptions)
        .opt_out(opt_out)
        .url(MIGRATION_URL)
}

const fn announced(
    code: &'static str,
    fix: &'static str,
    exceptions: &'static str,
    opt_out: &'static str,
) -> RuleHelp {
    RuleHelp::new(code, fix)
        .exceptions(exceptions)
        .opt_out(opt_out)
        .url(ANNOUNCED_URL)
}

pub(crate) const ANNOUNCED: &[RuleHelp] = &[
    announced(
        "shopware.migration.announced.internal",
        "Stop using the class or method before the version in the message: it leaves the \
         public API then. Look for the replacement in its deprecation note or the upgrade guide.",
        "Code in the package that declares it, and code marked @deprecated tag:<version> for \
         the same version, is not reported.",
        "Mark the class or function that goes away with the change: @deprecated tag:<version>.",
    ),
    announced(
        "shopware.migration.announced.final",
        "Stop extending the class; decorate the service or use its extension points. There \
         is no declaration that works before and after the change.",
        "",
        "Mark the subclass @deprecated tag:<version> when it is removed with the change.",
    ),
    announced(
        "shopware.migration.announced.abstract",
        "Implement the method in the subclass now; an implementation is valid before and \
         after the change.",
        "A subclass that inherits an implementation from a class in between is not reported.",
        "",
    ),
    announced(
        "shopware.migration.announced.visibility",
        "Stop calling the method or reading the property from outside the scope it will be \
         visible in.",
        "Access from a scope that stays allowed (the class itself, or a subclass for \
         protected) is not reported.",
        "",
    ),
    announced(
        "shopware.migration.announced.parameter.removed",
        "Stop passing the argument; the method ignores it from the version in the message.",
        "",
        "",
    ),
    announced(
        "shopware.migration.announced.parameter.renamed",
        "Pass the argument by position instead of by name: no name is valid before and \
         after the change.",
        "",
        "",
    ),
    announced(
        "shopware.migration.announced.parameter.required",
        "Pass the new argument by position now, after the existing ones; Shopware already \
         accepts it.",
        "Calls with a spread argument are not judged.",
        "",
    ),
    announced(
        "shopware.migration.announced.parameter.type",
        "Pass a value of the announced type.",
        "Only values that can never fit are reported: an int|string value for a parameter \
         narrowed to int is not.",
        "",
    ),
    announced(
        "shopware.migration.announced.property.readonly",
        "Stop assigning the property from outside its class; pass the value to the \
         constructor or use the method that sets it.",
        "",
        "",
    ),
    announced(
        "shopware.migration.announced.property.type",
        "Assign a value of the announced type.",
        "Only values that can never fit are reported.",
        "",
    ),
    announced(
        "shopware.migration.announced.property.redeclared",
        "Remove the redeclaration and use the inherited property; no declaration is valid \
         before and after the change.",
        "",
        "",
    ),
    announced(
        "shopware.migration.announced.type.widened",
        "Handle the announced type where the value is used: check for null before \
         dereferencing or passing it on, or use ?->.",
        "A use that already accepts the wider type is not reported, nor one after a check \
         such as !== null.",
        "",
    ),
    announced(
        "shopware.migration.announced.hierarchy",
        "Pass, return or store a value that still has the expected type, or accept the class \
         itself. For an EntitySearchResult the quick fix uses getEntities(), which works in \
         every version.",
        "Only native types are checked, because PHP does not enforce PHPDoc types. A type that \
         also accepts the class after the change is not reported.",
        "",
    ),
    announced(
        "shopware.migration.announced.exception",
        "Handle what the method does instead: catch the announced exception as well as the \
         current one, or check the returned value when it stops throwing.",
        "Only a catch of exactly the exception that goes away is reported, inside the function \
         with the call. It is read from @throws or the description of the change. A try that \
         also catches the announced exceptions, or \\Throwable, is not reported.",
        "",
    ),
    announced(
        "shopware.migration.announced.experimental",
        "Nothing has to change yet. Avoid building more on the class, and move to the named \
         successor once Shopware declares it stable.",
        "A hint, shown once per file: at the import, or else at the first use.",
        "",
    ),
];

const MIGRATION_SCOPE: &str = "Reported only when the Shopware target version is known \
                               (shopware.targetVersion, or shopware/core in composer.lock) and \
                               has reached the version in the message.";

pub(crate) const MIGRATION: &[RuleHelp] = &[
    help(
        "shopware.migration.api.class.rename",
        "Use the new class name; the quick fix \"Rename class\" rewrites the use statement \
         and the references.",
        "Short-name uses of an imported class are not reported separately, only the import. \
         A grouped use statement is reported without a quick fix.",
        "",
    ),
    help(
        "shopware.migration.api.method.rename",
        "Call the new method name; a quick fix renames the call.",
        MIGRATION_SCOPE,
        "",
    ),
    help(
        "shopware.migration.api.static_method.rename",
        "Call the replacement the message names; a quick fix rewrites the call.",
        MIGRATION_SCOPE,
        "",
    ),
    help(
        "shopware.migration.api.constant.rename",
        "Read the constant from the class the message names; a quick fix moves the reference.",
        MIGRATION_SCOPE,
        "",
    ),
    help(
        "shopware.migration.api.property",
        "Call the getter the message names in place of reading the property; a quick fix \
         does it.",
        "An assignment to the property is reported without a quick fix.",
        "",
    ),
    help(
        "shopware.migration.api.exception_factory",
        "Create the exception through the static factory the message names; a quick fix \
         replaces the `new` expression.",
        MIGRATION_SCOPE,
        "",
    ),
    help(
        "shopware.migration.annotation.route_defaults",
        "Move the annotation into the defaults of @Route (_captcha, _loginRequired, \
         _routeScope); a quick fix does it.",
        "A @RouteScope whose scopes are not a literal list is reported without a quick fix.",
        "",
    ),
    help(
        "shopware.migration.cart_behavior.permission",
        "Check $behavior->hasPermission(CheckoutPermissions::SKIP_CART_PERSISTENCE) \
         instead; a quick fix rewrites the call and adds the import.",
        MIGRATION_SCOPE,
        "",
    ),
    help(
        "shopware.migration.context_metadata.state",
        "Set the indexing flag with $context->addState(); a quick fix rewrites the call.",
        MIGRATION_SCOPE,
        "",
    ),
    help(
        "shopware.migration.entity_extension.entity_name",
        "Implement getEntityName() returning the entity name (Definition::ENTITY_NAME) and, \
         from 6.7, remove getDefinitionClass(); a quick fix does it when the definition class \
         can be read from getDefinitionClass().",
        "",
        "",
    ),
    help(
        "shopware.migration.entity_search_result.get_entities",
        "Read from `$result->getEntities()` and iterate or count that collection. The quick fix handles reads. Review writes and calls such as `slice()` manually because moving the call can change the object modified or the return type.",
        "Reported from Shopware 6.8 on, and before that for the methods the installed \
         EntitySearchResult marks as deprecated.",
        "",
    ),
    help(
        "shopware.migration.faker.property_call",
        "Call the Faker formatter as a method ($faker->name()); a quick fix adds the parentheses.",
        "",
        "",
    ),
    help(
        "shopware.migration.message_handler.subscriber",
        "Replace AbstractMessageHandler with a handler class marked #[AsMessageHandler] \
         whose __invoke() takes the message; a quick fix converts the class.",
        "A class that has both handle() and __invoke() is reported without a quick fix.",
        "",
    ),
    help(
        "shopware.migration.price_definition.filterable",
        "Implement FilterableInterface on the price definition; a quick fix adds it.",
        MIGRATION_SCOPE,
        "",
    ),
    help(
        "shopware.migration.product_stream.enrich_criteria",
        "Call $builder->enrichCriteria($criteria, ...) in place of adding the result of \
         buildFilters(); a quick fix rewrites the common patterns and marks the others with a \
         TODO comment.",
        MIGRATION_SCOPE,
        "",
    ),
    help(
        "shopware.migration.reflection_helper.native",
        "Use PHP's ReflectionMethod, ReflectionProperty or ReflectionClass directly; a \
         quick fix rewrites the call.",
        "Calls with named or spread arguments are reported without a quick fix.",
        "",
    ),
    help(
        "shopware.migration.reverse_proxy.ban_all",
        "Implement banAll() on the gateway; a quick fix adds an implementation that bans \
         everything.",
        "",
        "",
    ),
    help(
        "shopware.migration.scheduled_task.exception_logger",
        "Take a Psr\\Log\\LoggerInterface in the constructor and pass it as the second \
         argument of parent::__construct(); a quick fix does both.",
        "Handlers without a constructor of their own are not reported.",
        "",
    ),
    help(
        "shopware.migration.arguments.remove",
        "Remove the argument or parameter the message names; a quick fix does it.",
        MIGRATION_SCOPE,
        "",
    ),
    help(
        "shopware.migration.arguments.add_default",
        "Pass the argument explicitly, with the value the message names, so the behavior \
         stays the same when the default changes; a quick fix adds it.",
        "Not reported when the argument is already passed, by position or by name.",
        "",
    ),
    help(
        "shopware.migration.declaration.interface_to_abstract",
        "Extend the abstract class the message names in place of implementing the \
         interface, and use it in type declarations; a quick fix does it.",
        "A class that already extends another class is reported without a quick fix.",
        "",
    ),
    help(
        "shopware.migration.declaration.parameter.add",
        "Add the parameter to the overriding method, as the message spells it; a quick fix \
         inserts it.",
        "Constructors and methods with a variadic parameter are not reported.",
        "",
    ),
    help(
        "shopware.migration.declaration.type",
        "Declare the type the message names on the overriding method; a quick fix sets it \
         and imports its classes.",
        "An override that declares something other than today's inherited type is left alone.",
        "",
    ),
    help(
        "shopware.migration.thumbnail.generate",
        "Call generate() with a MediaCollection; a quick fix wraps the single media entity.",
        MIGRATION_SCOPE,
        "",
    ),
];

pub(crate) const CRITERIA: &[RuleHelp] = &[help(
    "shopware.criteria.id-filter",
    "Pass the IDs to the constructor: new Criteria($ids). A quick fix does this when \
         the Criteria is created in the same block and the statement adds no other filter.",
    "Only an id filter passed directly to addFilter() is reported: inside NotFilter, \
         OrFilter or MultiFilter, or as a post filter, it does not restrict the search to \
         the IDs.",
    "",
)];
