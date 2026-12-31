//! Rule help for Shopware Store review, API contract, JS, XML and theme rules.

use swlsp_lsp::RuleHelp;

const STORE_REVIEW_URL: &str =
    "https://github.com/shopware/shopware-lsp/blob/main/docs/store-review-rules.md";
const PHP_PREFLIGHT_URL: &str = "https://github.com/shopware/shopware-lsp/blob/main/docs/store-review-rules.md#php-preflight-checks";

const fn help(
    code: &'static str,
    fix: &'static str,
    exceptions: &'static str,
    opt_out: &'static str,
) -> RuleHelp {
    RuleHelp::new(code, fix)
        .exceptions(exceptions)
        .opt_out(opt_out)
}

const fn review_help(
    code: &'static str,
    fix: &'static str,
    exceptions: &'static str,
    opt_out: &'static str,
) -> RuleHelp {
    help(code, fix, exceptions, opt_out).url(STORE_REVIEW_URL)
}

const fn preflight_help(
    code: &'static str,
    fix: &'static str,
    exceptions: &'static str,
    opt_out: &'static str,
) -> RuleHelp {
    help(code, fix, exceptions, opt_out).url(PHP_PREFLIGHT_URL)
}

pub(crate) const STORE_REVIEW: &[RuleHelp] = &[
    review_help(
        "shopware.php.superglobal",
        "Read the value from the Symfony Request the controller or subscriber receives \
         ($request->query, $request->request, $request->files).",
        "$_SERVER, $_ENV, $_COOKIE and $_SESSION are not reported.",
        "",
    ),
    review_help(
        "shopware.php.function.disallowed",
        "Remove the call. For diagnostics use a PSR logger; to stop a request throw an \
         exception or return a response.",
        "Methods and namespaced functions with the same name are not reported.",
        "",
    ),
    preflight_help(
        "shopware.php.function.debug_output",
        "Remove the call, or log the value. To format a value into a string pass true as the \
         second argument of print_r() or var_export().",
        "print_r($value, true) and var_export($value, true) return a string and are not reported.",
        "",
    ),
    review_help(
        "shopware.php.session.function",
        "Use the session of the request: $request->getSession().",
        "",
        "",
    ),
    review_help(
        "shopware.php.glob_brace",
        "Call glob() once per alternative and merge the results; GLOB_BRACE does not exist on \
         every platform (Alpine/musl).",
        "",
        "",
    ),
    review_help(
        "shopware.php.tls.verification_disabled",
        "Keep certificate and host verification on. For a private CA configure its \
         certificate (CURLOPT_CAINFO, the `cafile` stream option) instead of disabling the check.",
        "Only literal option values are judged; a value from a variable is not reported.",
        "",
    ),
    review_help(
        "shopware.php.crypto.predictable_salt",
        "Do not pass a salt: password_hash() generates one. Replace crypt() with password_hash().",
        "A salt that is not a string literal is not reported.",
        "",
    ),
    review_help(
        "shopware.php.crypto.weak_key",
        "Use at least 2048 bits for RSA keys.",
        "Only a literal private_key_bits value is judged.",
        "",
    ),
    review_help(
        "shopware.php.cookie.insecure",
        "Pass secure: true (the sixth argument, or the `secure` key of the options array).",
        "A call whose options come from a variable is not reported.",
        "",
    ),
    review_help(
        "shopware.php.cookie.symfony_insecure",
        "Pass secure: true to new Cookie() or Cookie::create(), or chain ->withSecure().",
        "A creation followed by ->withSecure() or ->withSecure(true) in the same chain is \
         not reported.",
        "",
    ),
    review_help(
        "shopware.php.foreign_key_checks.disabled",
        "Leave FOREIGN_KEY_CHECKS alone in a migration or plugin update: delete or migrate \
         rows in dependency order, children before parents.",
        "Only strings inside update() of a MigrationStep or Plugin subclass are reported; \
         updateDestructive() is not.",
        "",
    ),
    review_help(
        "shopware.php.repository.in_loop",
        "Collect the IDs first and run one search or one write with all of them outside the \
         loop; for writes pass all payloads to a single upsert().",
        "The expression a foreach iterates over, the initializer of a for loop, and chunked \
         batch writes (iterating over array_chunk() or flushing on a count($batch) threshold \
         and resetting $batch = []) are not reported.",
        "",
    ),
    preflight_help(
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
    review_help(
        "shopware.php.internal.class_extension",
        "Do not extend the class. Decorate the service through its abstract class or \
         interface, or subscribe to the events it dispatches.",
        "",
        "",
    ),
    review_help(
        "shopware.php.internal.method_call",
        "Call the public API that wraps the method; internal methods change without notice \
         between minor versions.",
        "Calls from the package that declares the method, and from the Shopware namespace \
         itself, are not reported.",
        "",
    ),
    review_help(
        "shopware.php.internal.function_call",
        "Use the public API instead; internal functions change without notice.",
        "Calls from the package that declares the function are not reported.",
        "",
    ),
    review_help(
        "shopware.php.decorator.concrete_extension",
        "Extend the abstract class named in the message and implement getDecorated(), so \
         other decorators of the same service keep working.",
        "",
        "",
    ),
    review_help(
        "shopware.php.session.constructor",
        "Read the session in the method that needs it; a constructor runs when the service \
         is built, possibly before a request exists, and starts the session for every request.",
        "",
        "",
    ),
    review_help(
        "shopware.php.session.payment_handler",
        "Carry the state in the order transaction (custom fields) or in the request data \
         bag; payment handlers also run without a storefront session (Store API, headless).",
        "",
        "",
    ),
    review_help(
        "shopware.php.session.store_api",
        "Store API routes are stateless: take the value from the request or the \
         SalesChannelContext, and keep state in the cart or the customer.",
        "",
        "",
    ),
    review_help(
        "shopware.php.scheduled_task.interval",
        "Return at least 300 seconds from getDefaultInterval(). For work that must run more \
         often dispatch a message when the triggering event happens.",
        "Only a literal return value is judged.",
        "",
    ),
    review_help(
        "shopware.php.user.store_token",
        "Do not read the store token of an administration user; it is the merchant's \
         credential for the Shopware Store.",
        "",
        "",
    ),
    review_help(
        "shopware.php.context.default",
        "Use the Context the caller already has: controllers and subscribers receive one, \
         and services should take it as a parameter. In console commands and scheduled tasks \
         use Context::createCLIContext().",
        "Not reported when the installed Shopware has no Context::createCLIContext() yet. \
         Tests may create a default context; suppress it there or switch the rule off for \
         the test directory.",
        "",
    ),
    review_help(
        "shopware.php.system_config.sales_channel",
        "Pass $context->getSalesChannelId() as the second argument, so a value overridden \
         for the sales channel is used.",
        "Checks a direct SalesChannelContext parameter and omitted channel IDs when a \
         ShopwareSalesChannelEvent parameter provides the context. The event check respects \
         an explicit scope. String variables are accepted as IDs.",
        "For an event, pass null explicitly for an intentionally global setting.",
    ),
    preflight_help(
        "shopware.php.system_config.constructor",
        "Keep the SystemConfigService in a property and read the value in the method that \
         uses it, with the sales channel ID of the current context.",
        "",
        "",
    ),
    review_help(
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
    review_help(
        "shopware.php.response.empty",
        "Return content, or state that there is none: new Response(null, \
         Response::HTTP_NO_CONTENT), or a JsonResponse with data.",
        "Status codes 204, 301, 302, 303, 304, 307 and 308 need no body. Arguments passed \
         through a spread are not judged.",
        "",
    ),
    review_help(
        "shopware.php.filesystem.local_write",
        "Write through a Flysystem filesystem service (shopware.filesystem.private or \
         .public), which also works with remote storage and several app servers. For a \
         temporary file build the path from sys_get_temp_dir().",
        "A path that mentions sys_get_temp_dir(), tempnam(), or a name containing temp or \
         tmp, and the standard streams, are not reported. Console commands that generate \
         files into the project (scaffolding) are a legitimate reason to suppress the finding.",
        "",
    ),
    preflight_help(
        "shopware.php.filesystem.getcwd",
        "Inject the %kernel.project_dir% parameter and build the path from it.",
        "",
        "",
    ),
    preflight_help(
        "shopware.php.state.translated_name",
        "Compare getTechnicalName() with the technical name of the state (for example \
         OrderTransactionStates::STATE_PAID).",
        "Printing the name and comparing two names with each other are not reported.",
        "",
    ),
    preflight_help(
        "shopware.php.message.entity_payload",
        "Put the ID in the message and load the entity in the handler. For a sales channel \
         context carry the sales channel ID and the context token, or the values the handler \
         needs.",
        "Only properties and constructor parameters of AsyncMessageInterface messages are \
         checked. A Context is not reported.",
        "",
    ),
    preflight_help(
        "shopware.php.route.get_mutation",
        "Move the write into a route that accepts POST, PATCH or DELETE. For a link sent by \
         mail, let the GET route show a confirmation page whose form posts the change.",
        "create() is not reported (logging a visit), nor are routes that also accept another \
         method.",
        "",
    ),
    preflight_help(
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
    review_help(
        "shopware.php.repository.ids_only",
        "Use searchIds(criteria, context) when the caller reads only the IDs.",
        "Checks direct search(...)->getIds() and search(...)->getEntities()->getIds() chains on repositories. Stored results are left alone.",
        "Suppress the suggestion if the entity hydration events are required.",
    ),
    review_help(
        "shopware.php.plugin.redundant_config_delete",
        "Let Shopware remove declared settings when uninstalling without retaining user data. Keep cleanup for custom keys where needed.",
        "From 6.3.5, checks deletePluginConfiguration($this) and simple SQL deletes of the plugin’s own configuration namespace during uninstall. Individual keys and additional predicates are skipped.",
        "Suppress intentional cleanup when the timing or scope matters.",
    ),
    review_help(
        "shopware.php.catch.silent_fallback",
        "Handle or log the failure before returning a fallback, or catch only the expected exception.",
        "Only a broad catch returning just [], null or false is checked.",
        "Document an intentional fallback with a comment in the block.",
    ),
    review_help(
        "shopware.php.context.cli_in_route",
        "Accept the request Context in the route action or use the framework context from its SalesChannelContext.",
        "Checks resolved Context::createCLIContext() calls in HTTP actions. Commands, task handlers and unannotated helpers are left alone.",
        "Suppress the call if an independent CLI context is intentional.",
    ),
    preflight_help(
        "shopware.php.catch.empty",
        "Handle the failure, log it, or rethrow. When ignoring it is right, catch the \
         specific exception.",
        "A catch of a specific exception class is not reported.",
        "Put a comment in the block that says why the failure can be ignored.",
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
        "admin.api.client-outdated",
        "Apply the quick fix, which writes the generated methods and their types again, or \
         run shopware-lsp check --fix.",
        "Checked for an Administration service file with a comment @admin-api-client and the \
         class name of a PHP controller, one line for each controller. A method is generated when its comment names the \
         route it requests, such as POST /api/_action/example/run; everything else in the \
         file is kept as it is. To write a generated method by hand, remove that comment. \
         Formatting is not compared. The controller is read as saved on disk.",
        "",
    ),
    help(
        "admin.api.client-controller",
        "Write the class name of the controller with its namespace after @admin-api-client.",
        "The class has to exist in the project and to have a route of the api scope below \
         /api/.",
        "",
    ),
    help(
        "shopware.decoration.abstraction",
        "Type-hint the abstract class the message names: another extension may decorate \
         the service, and its decorator is not an instance of the concrete class.",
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
        "shopware.store.asset-dependency",
        "Declare shopware/administration or shopware/storefront in Composer require when the plugin ships that entry point.",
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
        "theme.icon.missing",
        "Use the name of an icon the pack contains, or name the pack that has it: \
         {% sw_icon 'name' style {'pack': 'solid'} %}.",
        "A pack given by a variable or declared in theme.json whose directory has no SVG icons yet is not checked.",
        "",
    ),
];
