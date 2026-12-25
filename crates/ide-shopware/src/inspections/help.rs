//! What to do about the Shopware PHP diagnostics: how to resolve a finding,
//! what each rule deliberately leaves alone, and how to mark a finding as
//! intended. Shown by the configuration catalog and the MCP tool
//! `shopware_explain_diagnostic`.
//!
//! Keep an entry in step with its rule: the catalog test fails for a code
//! no inspection declares.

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

pub(crate) const STORE_REVIEW: &[RuleHelp] = &[
    help(
        "shopware.php.superglobal",
        "Read the value from the Symfony Request the controller or subscriber receives \
         ($request->query, $request->request, $request->files).",
        "$_SERVER, $_ENV, $_COOKIE and $_SESSION are not reported.",
        "",
    ),
    help(
        "shopware.php.function.disallowed",
        "Remove the call. For diagnostics use a PSR logger; to stop a request throw an \
         exception or return a response.",
        "Methods and namespaced functions with the same name are not reported.",
        "",
    ),
    help(
        "shopware.php.function.debug_output",
        "Remove the call, or log the value. To format a value into a string pass true as the \
         second argument of print_r() or var_export().",
        "print_r($value, true) and var_export($value, true) return a string and are not reported.",
        "",
    ),
    help(
        "shopware.php.session.function",
        "Use the session of the request: $request->getSession().",
        "",
        "",
    ),
    help(
        "shopware.php.glob_brace",
        "Call glob() once per alternative and merge the results; GLOB_BRACE does not exist on \
         every platform (Alpine/musl).",
        "",
        "",
    ),
    help(
        "shopware.php.tls.verification_disabled",
        "Keep certificate and host verification on. For a private CA configure its \
         certificate (CURLOPT_CAINFO, the `cafile` stream option) instead of disabling the check.",
        "Only literal option values are judged; a value from a variable is not reported.",
        "",
    ),
    help(
        "shopware.php.crypto.predictable_salt",
        "Do not pass a salt: password_hash() generates one. Replace crypt() with password_hash().",
        "A salt that is not a string literal is not reported.",
        "",
    ),
    help(
        "shopware.php.crypto.weak_key",
        "Use at least 2048 bits for RSA keys.",
        "Only a literal private_key_bits value is judged.",
        "",
    ),
    help(
        "shopware.php.cookie.insecure",
        "Pass secure: true (the sixth argument, or the `secure` key of the options array).",
        "A call whose options come from a variable is not reported.",
        "",
    ),
    help(
        "shopware.php.cookie.symfony_insecure",
        "Pass secure: true to new Cookie() or Cookie::create(), or chain ->withSecure().",
        "A creation followed by ->withSecure() or ->withSecure(true) in the same chain is \
         not reported.",
        "",
    ),
    help(
        "shopware.php.foreign_key_checks.disabled",
        "Leave FOREIGN_KEY_CHECKS alone in a migration or plugin update: delete or migrate \
         rows in dependency order, children before parents.",
        "Only strings inside update() of a MigrationStep or Plugin subclass are reported; \
         updateDestructive() is not.",
        "",
    ),
    help(
        "shopware.php.repository.in_loop",
        "Collect the IDs first and run one search or one write with all of them outside the \
         loop; for writes pass all payloads to a single upsert().",
        "The expression a foreach iterates over and the initializer of a for loop run once \
         and are not reported.",
        "",
    ),
    help(
        "shopware.migration_step.create_unguarded",
        "Write CREATE TABLE IF NOT EXISTS; a quick fix adds it. A migration runs again \
         after a failed update, on a restored database, or when a plugin is reinstalled \
         with its data kept.",
        "A temporary table, and a statement in a method that checks what exists first or \
         sits in a try block, are not reported. SQL assembled at runtime is not looked at.",
        "A migration that already ran everywhere can keep its finding suppressed: \
         // @phpstan-ignore shopware.migration_step.create_unguarded.",
    ),
    help(
        "shopware.migration_step.add_unguarded",
        "Check first: if (!$this->columnExists($connection, 'table', 'column')) for a \
         column, indexExists() or a query on information_schema for a key. MySQL has no \
         ADD COLUMN IF NOT EXISTS.",
        "Not reported when the method, or every caller of the helper method, calls \
         something named …exist…, reads the schema (SHOW …, information_schema, the \
         schema manager) before the statement, or runs it in a try block; and not for a \
         table the migration creates itself.",
        "Suppress a migration that already ran everywhere with a comment on the line.",
    ),
    help(
        "shopware.migration_step.destructive_update",
        "Move the statement to updateDestructive(), which runs once every server has the \
         new code. For a NOT NULL column, add a default or allow NULL.",
        "Reported for dropping and renaming tables and columns, and for adding a NOT NULL \
         column without a default, in update() and its helpers. Dropping an index or a \
         foreign key is not reported, and neither is anything done to a table the \
         migration creates itself.",
        "Suppress it where no rolling deployment has to be supported.",
    ),
    help(
        "shopware.migration_step.insert_unguarded",
        "Use INSERT IGNORE or ON DUPLICATE KEY UPDATE, or read the row first and insert \
         only when it is missing.",
        "Off unless configured. Not reported after a read of rows or a check in the same \
         method, in a try block, or for a table the migration creates itself.",
        "",
    ),
    help(
        "shopware.php.route.scope_missing",
        "Set the scope on the route or once on the controller class: \
         #[Route(defaults: [PlatformRequest::ATTRIBUTE_ROUTE_SCOPE => [StorefrontRouteScope::ID]])].",
        "Reported only where Shopware is installed. A scope given on the class counts for \
         every action.",
        "",
    ),
    help(
        "shopware.php.route.scope_path",
        "Start the path with /api/ for the api scope and with /store-api/ for the store-api \
         scope; the scope refuses a request to any other path.",
        "A path that is not a known string, a route with several scopes and the other \
         scopes are not checked.",
        "",
    ),
    help(
        "shopware.php.route.name_prefix",
        "Name the route frontend.*, widgets.* or payment.*. The storefront router adds the \
         sales channel URL only to those names when it generates a link.",
        "Only a route whose one scope is storefront is checked.",
        "",
    ),
    help(
        "shopware.php.route.methods_missing",
        "Name the HTTP methods the action handles: methods: ['GET'] or [Request::METHOD_POST].",
        "Methods given on the controller class count for every action.",
        "",
    ),
    help(
        "shopware.php.route.default_ineffective",
        "Remove the default, or move the route to a scope that acts on it. Privileges \
         (_acl) are only checked in the api scope; the customer login, the context token \
         and the HTTP cache only exist in the storefront and store-api scopes; \
         XmlHttpRequest is only read in the storefront scope.",
        "Only these defaults are checked, and only where every scope of the route is known.",
        "",
    ),
    help(
        "shopware.php.route.xml_http_request",
        "Add 'XmlHttpRequest' => true to the route defaults when the action is requested \
         with XMLHttpRequest, which Shopware's HttpClient does.",
        "Reported for a storefront action whose return type is JsonResponse. A request \
         made with fetch() does not send the header Shopware looks at and is not refused, \
         so the finding does not apply to an action only called that way.",
        "",
    ),
    help(
        "shopware.php.route.entity_response",
        "In a Store API route, return a StoreApiResponse with the entity, collection or a \
         struct: it is encoded with the fields flagged ApiAware only. In a storefront \
         action, build the array from the values the page needs.",
        "Reported for JsonResponse and $this->json() in the store-api and storefront \
         scopes, when the data is an entity, an entity collection or a search result, an \
         array literal holding one, or the result of jsonSerialize() or getVars() on one. \
         Data built in a variable first is checked by its type only.",
        "",
    ),
    help(
        "shopware.php.route.attribute_literal",
        "Write the route default with the constant Shopware declares for it, such as \
         PlatformRequest::ATTRIBUTE_ROUTE_SCOPE and StorefrontRouteScope::ID; a quick fix \
         replaces the string.",
        "Only keys starting with an underscore that PlatformRequest has an ATTRIBUTE_ \
         constant for, and the values of the route scope. The quick fix writes the short \
         class name where the file imports the class, and the qualified name otherwise.",
        "",
    ),
    help(
        "shopware.php.repository.unbounded_search",
        "Restrict the Criteria: pass IDs, add a filter or setLimit(), or iterate with \
         RepositoryIterator. When only IDs or a count are needed use searchIds() or an aggregation.",
        "Sorting and loading associations alone do not restrict the rows. The rule skips \
         searchIds(), Criteria with IDs, other method calls on the Criteria, and Criteria \
         passed to or received from another function. \
         Neither is a search of a configuration table that stays small, such as app, \
         language, currency or sales_channel: the entity is read from the collection the \
         repository is typed with (EntityRepository<AppCollection>) or from the name of \
         the variable (appRepository).",
        "List a small table of the project under shopware.smallEntities.add in \
         .config/shopware-lsp.yaml, and a built-in one that is large in the project under \
         shopware.smallEntities.remove.",
    ),
    help(
        "shopware.php.internal.class_extension",
        "Do not extend the class. Decorate the service through its abstract class or \
         interface, or subscribe to the events it dispatches.",
        "",
        "",
    ),
    help(
        "shopware.php.internal.method_call",
        "Call the public API that wraps the method; internal methods change without notice \
         between minor versions.",
        "Calls from the package that declares the method, and from the Shopware namespace \
         itself, are not reported.",
        "",
    ),
    help(
        "shopware.php.internal.function_call",
        "Use the public API instead; internal functions change without notice.",
        "Calls from the package that declares the function are not reported.",
        "",
    ),
    help(
        "shopware.php.decorator.concrete_extension",
        "Extend the abstract class named in the message and implement getDecorated(), so \
         other decorators of the same service keep working.",
        "",
        "",
    ),
    help(
        "shopware.php.session.constructor",
        "Read the session in the method that needs it; a constructor runs when the service \
         is built, possibly before a request exists, and starts the session for every request.",
        "",
        "",
    ),
    help(
        "shopware.php.session.payment_handler",
        "Carry the state in the order transaction (custom fields) or in the request data \
         bag; payment handlers also run without a storefront session (Store API, headless).",
        "",
        "",
    ),
    help(
        "shopware.php.session.store_api",
        "Store API routes are stateless: take the value from the request or the \
         SalesChannelContext, and keep state in the cart or the customer.",
        "",
        "",
    ),
    help(
        "shopware.php.scheduled_task.interval",
        "Return at least 300 seconds from getDefaultInterval(). For work that must run more \
         often dispatch a message when the triggering event happens.",
        "Only a literal return value is judged.",
        "",
    ),
    help(
        "shopware.php.user.store_token",
        "Do not read the store token of an administration user; it is the merchant's \
         credential for the Shopware Store.",
        "",
        "",
    ),
    help(
        "shopware.php.context.default",
        "Use the Context the caller already has: controllers and subscribers receive one, \
         and services should take it as a parameter. In console commands and scheduled tasks \
         use Context::createCLIContext().",
        "Not reported when the installed Shopware has no Context::createCLIContext() yet. \
         Tests may create a default context; suppress it there or switch the rule off for \
         the test directory.",
        "",
    ),
    help(
        "shopware.php.system_config.sales_channel",
        "Pass $context->getSalesChannelId() as the second argument, so a value overridden \
         for the sales channel is used.",
        "Checks a direct SalesChannelContext parameter and omitted channel IDs when a \
         ShopwareSalesChannelEvent parameter provides the context. The event check respects \
         an explicit scope. String variables are accepted as IDs.",
        "For an event, pass null explicitly for an intentionally global setting.",
    ),
    help(
        "shopware.php.system_config.constructor",
        "Keep the SystemConfigService in a property and read the value in the method that \
         uses it, with the sales channel ID of the current context.",
        "",
        "",
    ),
    help(
        "shopware.php.listener.route_condition",
        "For a listener restricted to one route, subscribe to the named event, such as \
         frontend.home.page.request. Check the execution order before removing the route guard. \
         For repository writes in kernel.controller_arguments, consider a domain event after \
         validation. Shopware has no route-specific controller_arguments event.",
        "Requires a leading return for other routes. Skips global work, nested checks, route \
         prefixes and argument listeners without a direct repository write. Route-specific \
         controller events require a minimum Shopware version of 6.6.10.",
        "If the original timing is intentional, disable this rule for the listener file.",
    ),
    help(
        "shopware.php.response.empty",
        "Return content, or state that there is none: new Response(null, \
         Response::HTTP_NO_CONTENT), or a JsonResponse with data.",
        "Status codes 204, 301, 302, 303, 304, 307 and 308 need no body. Arguments passed \
         through a spread are not judged.",
        "",
    ),
    help(
        "shopware.php.filesystem.local_write",
        "Write through a Flysystem filesystem service (shopware.filesystem.private or \
         .public), which also works with remote storage and several app servers. For a \
         temporary file build the path from sys_get_temp_dir().",
        "A path that mentions sys_get_temp_dir(), tempnam(), or a name containing temp or \
         tmp, and the standard streams, are not reported. Console commands that generate \
         files into the project (scaffolding) are a legitimate reason to suppress the finding.",
        "",
    ),
    help(
        "shopware.php.filesystem.getcwd",
        "Inject the %kernel.project_dir% parameter and build the path from it.",
        "",
        "",
    ),
    help(
        "shopware.php.state.translated_name",
        "Compare getTechnicalName() with the technical name of the state (for example \
         OrderTransactionStates::STATE_PAID).",
        "Printing the name and comparing two names with each other are not reported.",
        "",
    ),
    help(
        "shopware.php.message.entity_payload",
        "Put the ID in the message and load the entity in the handler. For a sales channel \
         context carry the sales channel ID and the context token, or the values the handler \
         needs.",
        "Only properties and constructor parameters of AsyncMessageInterface messages are \
         checked. A Context is not reported.",
        "",
    ),
    help(
        "shopware.php.route.get_mutation",
        "Move the write into a route that accepts POST, PATCH or DELETE. For a link sent by \
         mail, let the GET route show a confirmation page whose form posts the change.",
        "create() is not reported (logging a visit), nor are routes that also accept another \
         method.",
        "",
    ),
    help(
        "shopware.php.route.acl_missing",
        "Add the privileges the action needs to the route: defaults: ['_acl' => \
         ['my_entity:update']]. Use privileges that exist; the Administration role must \
         grant them.",
        "Routes with an _acl default on the method or the class, routes without a methods \
         list, GET-only routes, and routes outside the api route scope are not reported. A \
         missing _acl is not proof of a missing check: writes through a repository with the \
         caller's context are checked by the DAL.",
        "Declare that the route needs no privilege of its own with an empty list: \
         defaults: ['_acl' => []]. Shopware treats it like no _acl.",
    ),
    help(
        "shopware.php.repository.ids_only",
        "Use searchIds(criteria, context) when the caller reads only the IDs.",
        "Checks direct search(...)->getIds() and search(...)->getEntities()->getIds() chains on repositories. Stored results are left alone.",
        "Suppress the suggestion if the entity hydration events are required.",
    ),
    help(
        "shopware.php.plugin.redundant_config_delete",
        "Let Shopware remove declared settings when uninstalling without retaining user data. Keep cleanup for custom keys where needed.",
        "From 6.3.5, checks deletePluginConfiguration($this) and simple SQL deletes of the plugin’s own configuration namespace during uninstall. Individual keys and additional predicates are skipped.",
        "Suppress intentional cleanup when the timing or scope matters.",
    ),
    help(
        "shopware.javascript.debug_output",
        "Remove temporary console.log, console.debug or console.trace calls from shipped scripts or guard them for development.",
        "Checks standalone calls in extension Administration and Storefront sources. Conditional branches, test files and error logging are skipped.",
        "Suppress intentional console output.",
    ),
    help(
        "shopware.php.catch.silent_fallback",
        "Handle or log the failure before returning a fallback, or catch only the expected exception.",
        "Only a broad catch returning just [], null or false is checked.",
        "Document an intentional fallback with a comment in the block.",
    ),
    help(
        "shopware.php.context.cli_in_route",
        "Accept the request Context in the route action or use the framework context from its SalesChannelContext.",
        "Checks resolved Context::createCLIContext() calls in HTTP actions. Commands, task handlers and unannotated helpers are left alone.",
        "Suppress the call if an independent CLI context is intentional.",
    ),
    help(
        "shopware.migration_step.timestamp_sequence",
        "Generate new steps with bin/console database:create-migration. Keep the timestamps of released migrations unchanged.",
        "Requires a regular sequence of at least three literal timestamps in the same directory. An isolated round number is accepted.",
        "Suppress the hint for deliberately sequenced or already shipped migrations.",
    ),
    help(
        "shopware.php.catch.empty",
        "Handle the failure, log it, or rethrow. When ignoring it is right, catch the \
         specific exception.",
        "A catch of a specific exception class is not reported.",
        "Put a comment in the block that says why the failure can be ignored.",
    ),
    help(
        "shopware.criteria.id-filter",
        "Pass the IDs to the constructor: new Criteria($ids). A quick fix does this when \
         the Criteria is created in the same block and the statement adds no other filter.",
        "Only an id filter passed directly to addFilter() is reported: inside NotFilter, \
         OrFilter or MultiFilter, or as a post filter, it does not restrict the search to \
         the IDs.",
        "",
    ),
];

pub(crate) const DAL_DEFINITION: &[RuleHelp] = &[
    help(
        "shopware.dal.entity_property.missing",
        "Add a property to the entity class with the name of the field (the second argument \
         of most fields, the first of association fields), plus a getter and a setter.",
        "Definitions without their own getEntityClass() hydrate ArrayEntity and are not \
         checked. Fields without a name argument (CustomFields, ReferenceVersionField, \
         TranslationsAssociationField) are not checked.",
        "",
    ),
    help(
        "shopware.dal.entity_property.readonly",
        "Remove readonly from the property; the DAL assigns it after constructing the entity.",
        "",
        "",
    ),
    help(
        "shopware.dal.entity_property.private",
        "Make the property protected; the entity hydrator cannot write private properties.",
        "",
        "",
    ),
    help(
        "shopware.dal.entity_property.getter_missing",
        "Add a getter named get, is or has followed by the property name.",
        "",
        "",
    ),
    help(
        "shopware.dal.entity_property.setter_missing",
        "Add a setter named set followed by the property name.",
        "Fields flagged Runtime or Computed need no setter.",
        "",
    ),
];

pub(crate) const ANNOUNCED: &[RuleHelp] = &[
    help(
        "shopware.migration.announced.internal",
        "Stop using the class or method before the version in the message: it leaves the \
         public API then. Look for the replacement in its deprecation note or the upgrade guide.",
        "Code in the package that declares it, and code marked @deprecated tag:<version> for \
         the same version, is not reported.",
        "Mark the class or function that goes away with the change: @deprecated tag:<version>.",
    ),
    help(
        "shopware.migration.announced.final",
        "Stop extending the class; decorate the service or use its extension points. There \
         is no declaration that works before and after the change.",
        "",
        "Mark the subclass @deprecated tag:<version> when it is removed with the change.",
    ),
    help(
        "shopware.migration.announced.abstract",
        "Implement the method in the subclass now; an implementation is valid before and \
         after the change.",
        "A subclass that inherits an implementation from a class in between is not reported.",
        "",
    ),
    help(
        "shopware.migration.announced.visibility",
        "Stop calling the method or reading the property from outside the scope it will be \
         visible in.",
        "Access from a scope that stays allowed (the class itself, or a subclass for \
         protected) is not reported.",
        "",
    ),
    help(
        "shopware.migration.announced.parameter.removed",
        "Stop passing the argument; the method ignores it from the version in the message.",
        "",
        "",
    ),
    help(
        "shopware.migration.announced.parameter.renamed",
        "Pass the argument by position instead of by name: no name is valid before and \
         after the change.",
        "",
        "",
    ),
    help(
        "shopware.migration.announced.parameter.required",
        "Pass the new argument by position now, after the existing ones; Shopware already \
         accepts it.",
        "Calls with a spread argument are not judged.",
        "",
    ),
    help(
        "shopware.migration.announced.parameter.type",
        "Pass a value of the announced type.",
        "Only values that can never fit are reported: an int|string value for a parameter \
         narrowed to int is not.",
        "",
    ),
    help(
        "shopware.migration.announced.property.readonly",
        "Stop assigning the property from outside its class; pass the value to the \
         constructor or use the method that sets it.",
        "",
        "",
    ),
    help(
        "shopware.migration.announced.property.type",
        "Assign a value of the announced type.",
        "Only values that can never fit are reported.",
        "",
    ),
    help(
        "shopware.migration.announced.property.redeclared",
        "Remove the redeclaration and use the inherited property; no declaration is valid \
         before and after the change.",
        "",
        "",
    ),
    help(
        "shopware.migration.announced.type.widened",
        "Handle the announced type where the value is used: check for null before \
         dereferencing or passing it on, or use ?->.",
        "A use that already accepts the wider type is not reported, nor one after a check \
         such as !== null.",
        "",
    ),
];

/// What every migration finding shares.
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

pub(crate) const PROJECT: &[RuleHelp] = &[
    help(
        "admin.api.request-unknown-key",
        "Remove the key from the request, or read it in the controller. In a declared \
         payload type a quick fix removes the member.",
        "Checked for an object literal, a constant that holds one and a parameter typed \
         with a type or interface of the same file. A controller that passes its request \
         or data bag on, reads a key that is not a literal, takes a Criteria or maps the \
         payload with a resolver of its own takes any key and is not checked. The \
         controller is read as saved on disk.",
        "",
    ),
    help(
        "admin.api.request-missing-key",
        "Send the key, or read it in the controller with a default value or after has(). \
         For a request of a declared type a quick fix adds the member to the type.",
        "Only reported when every key of the request is known: an object literal without \
         a spread or a computed key, or a declared type. A key the controller reads with \
         a default, tests with has() or reads as a boolean may be left out.",
        "",
    ),
    help(
        "admin.api.response-type",
        "Change the declared type to what the controller answers; a quick fix removes a \
         member the controller does not answer or corrects string, number and boolean.",
        "Checked for a method that sends one request and returns Promise<Name>, where \
         Name is a type or interface of the same file with members. Only the members the \
         type declares are compared: a key the controller answers and the type leaves \
         out is not reported. A controller with several different answers is not checked.",
        "",
    ),
    help(
        "storefront.plugin-system.import",
        "Use window.PluginManager and window.PluginBaseClass; a quick fix replaces the import.",
        "Reported from Shopware 6.6 on. An import that does not bind a default name is \
         reported without a quick fix.",
        "",
    ),
    help(
        "storefront.dom-access.deprecated",
        "Call the DOM API on the element: querySelector(), getAttribute(), dataset. A quick \
         fix rewrites the common calls; DomAccess throws for a missing element or \
         attribute where the DOM API returns null, so check each call. The import can be \
         removed by a quick fix once nothing uses it.",
        "Reported from Shopware 6.7 on, for the default import of the helper.",
        "",
    ),
    help(
        "storefront.http-client.deprecated",
        "Use fetch(): await the response and read it with text() or json().",
        "Reported from Shopware 6.7 on, at the import.",
        "",
    ),
    help(
        "storefront.query-string.deprecated",
        "Use URLSearchParams. A quick fix rewrites parse() and stringify() with one \
         argument; repeated keys become the last value and values stay strings, so check \
         each call.",
        "Reported from Shopware 6.7 on, for the default import of the package.",
        "",
    ),
    help(
        "app_script.invalid-aggregation-type",
        "Use a case-sensitive aggregation type such as sum, avg, stats, terms or histogram. The quick fix corrects a close spelling.",
        "Only literal types in resolved criteria are checked. A nested aggregation is checked under terms, histogram or filter.",
        "Suppress this warning if a custom parser provides another aggregation type.",
    ),
    help(
        "app_script.invalid-aggregation-value",
        "Give each aggregation a non-empty, non-numeric name. Use a list of filters and a nested aggregation for filter. Histogram intervals are minute, hour, day, week, month, quarter and year.",
        "The inspection skips computed values and does not validate time zones or date formats. Histogram intervals are case-insensitive.",
        "Suppress this warning if the project accepts another form of the value.",
    ),
    help(
        "app_script.invalid-filter-choice",
        "Use a backed enum value or one of the strict DAL choices shown in the warning. Select the quick fix for a unique close spelling in a quoted string.",
        "Checks Twig repository equality filters, shorthand maps and equalsAny or equalsAll lists when the field is known. Skips dynamic values, nulls, incomplete sets, documentation-only lists and partial-match filters.",
        "Suppress this warning for an intentional query for a legacy value.",
    ),
    help(
        "app_script.invalid-filter-value",
        "Give equals a scalar or null. For multiple values, use equalsAny or equalsAll with a non-empty list of scalars or nulls. Range comparisons accept numbers, non-empty strings and null.",
        "Only literal values in resolved criteria are checked. The inspection skips computed values and does not validate date interval syntax or field-specific types.",
        "Suppress this warning if a project-specific parser accepts the value.",
    ),
    help(
        "app_script.invalid-filter-type",
        "Use a supported filter type such as equals, equalsAny, range or multi. Type names are case-sensitive. The quick fix corrects a close spelling.",
        "Only literal type names in structured filters are checked. Shorthand filters and dynamic types are skipped.",
        "Suppress this warning if a project-specific parser accepts this filter type.",
    ),
    help(
        "app_script.invalid-filter-operator",
        "Use AND or OR for multi, or AND, OR or XOR for not. Range keys are gt, gte, lt and lte. The operator for since and until also accepts eq and neq.",
        "Dynamic operators are skipped. Omitted logical operators default to AND.",
        "Suppress this warning if the project extends the set of operators.",
    ),
    help(
        "app_script.invalid-sort-direction",
        "Use ASC or DESC for the order of a sort entry. An unsupported direction falls back to ascending order.",
        "Lowercase and mixed-case directions are valid. Omitted directions, dynamic values and simple string sorts are skipped.",
        "Omit order to use ascending order, or suppress this warning for a custom parser.",
    ),
    help(
        "app_script.missing-criteria-property",
        "Supply the properties named in the warning. For example, an equals filter needs field and value, and a sort entry needs field.",
        "Dynamic values count as present. Incomplete hashes, computed keys and ambiguous criteria are skipped.",
        "Suppress this warning if a project-specific parser supplies the missing properties.",
    ),
    help(
        "app_script.unknown-aggregation-result",
        "Use the exact result name from the criteria that produced this collection. For a filter, use the wrapped aggregation's name. The quick fix replaces the lookup name when one close spelling stands out.",
        "Only literal get() names on resolved repository or store aggregation results are checked. Computed names, incomplete lists, duplicate names and ambiguous assignments are skipped.",
        "Suppress this warning on the lookup if an extension supplies the result at runtime.",
    ),
    help(
        "app_script.unknown-field",
        "Use a DAL property name from the entity at this point in the criteria path. The quick fix replaces the misspelled segment when one close match stands out.",
        "Only literal paths on known repository or store entities are checked. Dynamic criteria, ambiguous bindings, unresolved association targets and runtime keys are skipped.",
        "Suppress the warning on the call if an optional extension provides the field at runtime.",
    ),
    help(
        "app_script.unknown-config-key",
        "Use a short key declared in this app's Resources/config/config.xml. The quick fix replaces a typo when there is one close match.",
        "Only literal services.config.app keys are checked. Dynamic keys, global config.get calls and apps without indexed fields are skipped.",
        "Suppress the warning for a key supplied at runtime.",
    ),
    help(
        "app_script.unknown-entity",
        "Use a DAL entity name from the project in repository, store or writer calls, including sync operations. A quick fix offers a unique close name.",
        "Only literal names are checked. Without a close match, runtime custom entities and workspaces without core entity definitions are skipped.",
        "Suppress the warning for an entity supplied by an optional extension.",
    ),
    help(
        "app_script.response-unused",
        "Pass the response to hook.setResponse() so Shopware sends it. The quick fix attaches the assigned response or wraps a discarded call.",
        "Only direct json, redirect and render calls on an available response service are checked. A response passed to other code may be handled there.",
        "Suppress the warning on a deliberately discarded response.",
    ),
    help(
        "app_script.service-unavailable",
        "Use a service the hook provides, or move the script to a hook that provides it. Check the registered hook or the directory under Resources/scripts.",
        "Scripts of a hook the index does not know are not checked.",
        "",
    ),
    help(
        "shopware.admin.dataset.permission-missing",
        "Narrow the Admin SDK selector or add the required read permission to manifest.xml with the quick fix.",
        "Only literal selectors on known datasets in an app with indexed Shopware entity definitions are checked. Unresolved fields and unselected associations are skipped.",
        "If a relation is always empty or unavailable, suppress this warning for that call.",
    ),
    help(
        "shopware.admin.dataset.unfiltered",
        "Pass { selectors: ['id', 'name'] } as the third argument to data.subscribe, choosing only the fields you need.",
        "Dynamic options, data.get calls and unknown datasets are skipped.",
        "Suppress the hint when the app needs the full dataset.",
    ),
    help(
        "app_script.write-permission-missing",
        "Choose the manifest permission your writer call needs. Delete requires delete. For upsert, choose create for inserts or update for existing records. Apps doing both need both grants.",
        "Checks literal writer targets, including sync operations. Upserts are reported only when neither write privilege is present. The app's own custom entities are already writable.",
        "Suppress this diagnostic if access is granted separately.",
    ),
    help(
        "app_script.unknown-writer-field",
        "Use a DAL property name on each writer row. A quick fix corrects a close spelling when the replacement is writable and unused.",
        "Checks literal upsert, delete and sync rows and follows known associations. Dynamic targets, ambiguous bindings and free-form JSON keys are skipped.",
        "Suppress the warning for fields supplied outside the indexed definitions.",
    ),
    help(
        "app_script.invalid-writer-payload",
        "Pass a list of non-empty field maps to upsert, delete or a sync operation. Use the quick fix to wrap a single known row in a list.",
        "Checks literal payloads and unambiguous local assignments. Named sync batches are supported. Dynamic values and uncertain keys are skipped.",
        "Suppress the warning if the payload is deliberately constructed for a different writer.",
    ),
    help(
        "app_script.invalid-writer-value",
        "Use the DAL field's input type in an upsert. Pass one map for a to-one association and a collection of maps for a to-many association. Quick fixes convert simple boolean and integer literals.",
        "Checks known literal values in direct and sync upserts. Float fields accept numeric strings. Null fields, dynamic expressions, unknown types and free-form JSON are skipped.",
        "Suppress this warning if a custom serializer accepts the supplied type.",
    ),
    help(
        "app_script.invalid-writer-choice",
        "Use a backed enum value or one of the field's strict choices in the upsert. A quick fix corrects a unique close spelling in a direct string literal.",
        "Checks known literals in direct and sync upserts. Skips documentation-only choices, incomplete sets, nulls, dynamic expressions and ambiguous rows. Shared values are never rewritten.",
        "Suppress the warning if a custom serializer deliberately accepts additional values.",
    ),
    help(
        "app_script.missing-required-field",
        "Supply the listed properties when creating a record, or provide its existing ID for a partial update. An owning association can supply its foreign key. In VS Code, insert missing fields and tab through the values.",
        "Checks top-level upserts with an omitted or literal null generated ID, including sync operations. Honors defaults and inherited values. Skips nested writes, ambiguous keys and possible updates.",
        "Suppress this warning if a custom write handler supplies the missing values.",
    ),
    help(
        "app_script.missing-delete-key",
        "Supply each missing primary key in the delete row. For a mapping entity, include both sides of the relationship.",
        "Checks direct deletes and sync deletes with known DAL keys. Shopware supplies version keys. Dynamic or ambiguous rows are skipped.",
        "Suppress the warning if a custom writer supplies the key.",
    ),
    help(
        "app_script.invalid-delete-field",
        "Use only primary key fields in delete rows. Other fields do not constrain which records Shopware deletes.",
        "Checks known fields on entities with indexed primary keys, including composite keys and sync deletes.",
        "Suppress the warning if the payload deliberately carries extra data.",
    ),
    help(
        "app_script.invalid-sync-operation",
        "Supply entity, action and payload in each writer.sync operation. Use upsert or delete and a non-empty payload. A quick fix corrects a close action name.",
        "Only complete, unambiguous operation hashes are checked. Computed values and uncertain assignments are skipped.",
        "Suppress the diagnostic on a deliberately nonstandard operation.",
    ),
    help(
        "app_script.permission-missing",
        "Add a <read> permission to the app's manifest.xml with the quick fix. Use services.config.app for the app's own settings.",
        "Checks services.config.get for system_config read access, direct repository reads, resolved associations in criteria paths and entity aggregations. The app's own custom entities and permissions that already grant read access are respected. Store API, writer calls and unresolved associations are skipped.",
        "Suppress the diagnostic if access is granted separately.",
    ),
    help(
        "shopware.dal.invalid-filter-choice",
        "Use a backed enum value or one of the strict DAL choices shown in the warning. Select the quick fix for a unique close spelling in a quoted string.",
        "Checks PHP equality filters and Administration Criteria.equals and Criteria.equalsAny when the field is known. Skips dynamic values, nulls, incomplete sets, documentation-only lists and partial-match filters.",
        "Suppress this warning for an intentional query for a legacy value.",
    ),
    help(
        "shopware.dal.unknown-field",
        "Use a DAL property or association on the entity named in the warning. The quick fix replaces only the misspelled segment when there is one close match.",
        "Checks literal paths in PHP and Administration Criteria passed to a known repository. PHP checks addAssociation, addAssociations, getAssociation and addFields using the repository collection type or explicit constructor service bindings. PHP filters can also use a known path prefix. Dynamic paths, ambiguous roots, runtime properties and JSON keys are skipped.",
        "Suppress this warning for fields supplied at runtime by an extension.",
    ),
    help(
        "shopware.dal.entity-not-found",
        "Correct the entity name; for a close name a quick fix offers it. Otherwise \
         declare the entity, or remove the code that asks for it.",
        "A name without a close match is only reported where Shopware's own entities are \
         indexed, and never when it starts with custom_entity_ or ce_, the prefixes of \
         custom entities created at runtime. A name that is not a string literal is not \
         checked.",
        "Guard an optional entity with EntityDefinition.has('name'); has() is not checked.",
    ),
    help(
        "shopware.decoration.abstraction",
        "Type-hint the abstract class the message names: another extension may decorate \
         the service, and its decorator is not an instance of the concrete class.",
        "",
        "",
    ),
    help(
        "shopware.entity_snapshot.invalid",
        "Do not edit snapshot files by hand: restore the file from version control, or \
         recreate it with the entity schema tools (shopware_entity_schema_preview and \
         shopware_entity_schema_apply).",
        "",
        "",
    ),
    help(
        "shopware.entity_snapshot.graph",
        "Restore the snapshot files from version control; their parent links no longer form \
         one history.",
        "",
        "",
    ),
    help(
        "shopware.entity_snapshot.parent_missing",
        "Restore the missing parent snapshots from version control; a snapshot may only be \
         removed together with everything that follows it.",
        "",
        "",
    ),
    help(
        "shopware.entity_snapshot.reconcile",
        "Two branches each added a snapshot. Reconcile them with the entity schema tool \
         shopware_entity_schema_reconcile, which writes one snapshot following both.",
        "",
        "",
    ),
    help(
        "shopware.entity_snapshot.migration_missing",
        "Restore the migration the snapshot references; a released migration must not be \
         deleted.",
        "",
        "",
    ),
    help(
        "shopware.entity_snapshot.migration_changed",
        "Revert the change to the migration and put it into a new migration; a migration \
         that has run on an installation is not run again.",
        "",
        "",
    ),
    help(
        "shopware.entity_snapshot.schema_drift",
        "The entity definitions were changed without a snapshot and migration. Apply the \
         change through the entity schema tools (shopware_entity_schema_load, _preview, \
         _apply), which write both.",
        "",
        "",
    ),
    help(
        "shopware.store.label",
        "Add extra.label to composer.json with a de-DE and an en-GB text.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.description",
        "Add extra.description with a de-DE and an en-GB text of 150 to 185 characters each.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.manufacturer-link",
        "Add extra.manufacturerLink with a de-DE and an en-GB URL.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.support-link",
        "Add extra.supportLink with a de-DE and an en-GB URL.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.composer.asset-dependency",
        "Name shopware/administration or shopware/storefront in composer.json. Quick fixes add it \
         to require (every shop needs it), require-dev (installed for development and analysis \
         only) or suggest (optional), with the constraint of shopware/core. Without the package \
         installed, the names it registers cannot be checked.",
        "Needs an indexed main.js or main.ts of the plugin. Packages in require, require-dev or \
         suggest and plugins requiring shopware/platform are skipped. An extension with \
         validation.store_compliance: true gets shopware.store.asset-dependency instead.",
        "List an optional integration in suggest.",
    ),
    help(
        "shopware.store.asset-dependency",
        "Declare shopware/administration or shopware/storefront in Composer require when the plugin ships that entry point. Quick fixes add it to require or suggest.",
        "Requires Store validation and an indexed main.js or main.ts. Packages declared in suggest and plugins requiring shopware/platform are skipped.",
        "List a genuinely optional integration in suggest.",
    ),
    help(
        "shopware.store.require-core",
        "Require shopware/core in composer.json with the version range the extension supports.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.name",
        "Add the package name (vendor/name) to composer.json.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.composer-description",
        "Add a top-level description to composer.json.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.license",
        "Set license to proprietary or to an SPDX identifier or expression such as MIT or (MIT OR Apache-2.0).",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.version",
        "Add a version such as 1.0.0 to composer.json; the Store release is created from it.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.authors",
        "Add at least one entry to authors in composer.json.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.plugin-class",
        "Set extra.shopware-plugin-class to the fully qualified name of the plugin class.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.autoload",
        "Add a psr-4 (or psr-0) namespace mapping to autoload so the plugin class can be loaded.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.icon",
        "Add the icon as a PNG file at src/Resources/config/plugin.png, or point extra.plugin-icon at the file.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.icon-size",
        "Scale the icon to between 84x84 and 256x256 pixels and compress it to at most 30 kB.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.app.author",
        "Add <author> to <meta> in manifest.xml.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.app.copyright",
        "Add <copyright> to <meta> in manifest.xml.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.app.icon",
        "Add the icon as a PNG file at Resources/config/plugin.png, or point <icon> in <meta> at the file.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.app.icon-size",
        "Scale the icon to between 84x84 and 256x256 pixels and compress it to at most 30 kB.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.app.license",
        "Add <license> to <meta> in manifest.xml.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.app.secret",
        "Remove <secret> from <setup> before the release; the Store generates the app secret, shown on the extension's detail page.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.app.php-file",
        "Remove the PHP file from the app; an app runs its logic in app scripts or on its own server.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.app.twig-location",
        "Move the template to Resources/views, or to Resources/scripts when it is an app script.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.store.theme.preview-media",
        "Set previewMedia in theme.json to an image path relative to the Resources directory, and make sure the file exists.",
        "Checked only for an extension that sets validation.store_compliance: true in \
         .shopware-extension.yml.",
        "",
    ),
    help(
        "shopware.admin_module.invalid",
        "Correct the description so that it fits the entity: name fields the entity has, give a field without a derived input a component, and keep every field in one card. The message names what is wrong.",
        "Only src/Resources/shopware-lsp/admin-modules.yaml of a plugin is read, and only entities the plugin defines itself can be described.",
        "",
    ),
    help(
        "shopware.admin_module.outdated",
        "Apply the quick fix \"Generate Administration modules\": it writes the files of every described module as one edit. When a generated file was edited by hand, move the change into a file of your own first (Shopware.Component.override and Twig blocks), or set managed: false on the page to take it over.",
        "Files outside the generated directory of a module are never compared or written, except the import of the module in main.js.",
        "Set managed: false on listing or detail: the page is written once more outside generated/ and never again.",
    ),
    help(
        "shopware.snippet.core-collision",
        "Prefix translation keys with the plugin name to keep the core text unchanged. Follow the related location to compare the original.",
        "Requires an indexed core definition of the same key in the same application and locale. Other plugins and different locales are excluded.",
        "Disable the hint for the files that deliberately override core text.",
    ),
    help(
        "shopware.snippet.file.missing-key",
        "Add the named keys with their translation; the main language file (the sibling with the same stem in en, else en-GB: storefront.en-GB.json for storefront.de-DE.json) defines them. The quick fix adds every missing key of the file at once, with the text of the main file to translate.",
        "A file without a main language file beside it, or without a locale in its name, is not compared.",
        "",
    ),
    help(
        "shopware.snippet.file.unknown-key",
        "Remove the key, or add it to the main language file when the snippet is used.",
        "A file without a main language file beside it, or without a locale in its name, is not compared.",
        "",
    ),
    help(
        "shopware.snippet.file.type-mismatch",
        "Give the key the same shape as in the main language file: a text where it has a text, an object where it has nested keys.",
        "A file without a main language file beside it, or without a locale in its name, is not compared.",
        "",
    ),
    help(
        "theme.icon.missing",
        "Use the name of an icon the pack contains, or name the pack that has it: \
         {% sw_icon 'name' style {'pack': 'solid'} %}.",
        "A pack given by a variable is not checked.",
        "",
    ),
    help(
        "twig.block.deprecated",
        "Override the block the upstream deprecation note names instead; the deprecated \
         block is removed with the version in the note.",
        "",
        "",
    ),
    help(
        "twig.block.redundant_override",
        "The block repeats its parent unchanged: remove the override, or replace its body \
         with {{ parent() }}; a quick fix does the latter.",
        "",
        "",
    ),
    help(
        "twig.versioning.comment_missing",
        "Add a {# shopware-block: <hash>@<version> #} comment that records which upstream \
         block the override was written against; a quick fix adds it.",
        "Off by default. Blocks that only delegate to parent() need no comment.",
        "",
    ),
    help(
        "twig.versioning.outdated",
        "The upstream block changed since the override was written. Compare the upstream \
         block, carry the change over where needed, then update the comment; quick fixes show \
         the diff and update the comment.",
        "",
        "",
    ),
    help(
        "twig.versioning.original_missing",
        "The upstream block is gone or moved. Find where the content lives now and move the \
         override there, or delete it.",
        "Blocks without a versioning comment are not reported.",
        "",
    ),
];
