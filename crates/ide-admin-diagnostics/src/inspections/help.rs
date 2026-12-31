//! What to do about the Administration diagnostics; see
//! [`swlsp_lsp::RuleHelp`].
//!
//! Many of these rules report only a likely misspelling: an unknown name
//! with no registered name close to it stays silent, because plugins and
//! runtime code can add components, directives and members the index does
//! not see.

use swlsp_lsp::RuleHelp;

const UPGRADE_6_5_URL: &str = "https://github.com/shopware/shopware/blob/trunk/UPGRADE-6.5.md";
const UPGRADE_6_7_URL: &str = "https://github.com/shopware/shopware/blob/trunk/UPGRADE-6.7.md";
const STORE_REVIEW_URL: &str = "https://github.com/shopware/shopware-lsp/blob/main/docs/store-review-rules.md#more-review-checks";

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

/// A Twig component the Meteor component library replaces.
macro_rules! migration {
    ($code:literal, $old:literal, $new:literal) => {
        help(
            concat!("admin.twig.migration.", $code),
            concat!(
                "Replace ",
                $old,
                " with ",
                $new,
                ". The quick fix \"Migrate ",
                $old,
                " to ",
                $new,
                "\" renames the tag and rewrites props, events and slots when the usage \
                 converts mechanically; otherwise migrate by hand and review what the \
                 message names."
            ),
            "Reported from Shopware 6.7, in .html.twig templates, once the project's \
             Administration marks the component deprecated or no longer registers it. A usage \
             with constructs that have no direct counterpart (a bound variant, conflicting \
             attributes, complex label slots) is reported without a quick fix.",
            "",
        )
        .url(UPGRADE_6_7_URL)
    };
}

const SPELLING: &str = "Reported only when a registered name is close to the one written; \
                        a name with no close match is taken for one added at runtime.";

pub(crate) const ADMIN: &[RuleHelp] = &[
    help(
        "admin.block-override.nested",
        "Move the inner <sw-block extends> out of the outer one; each override is declared \
         on its own, at the top level of the template.",
        "<sw-block> without extends is a new block, not an override, and may be nested.",
        "",
    ),
    help(
        "admin.block-override.conditional",
        "Declare the override unconditionally and put the v-if (or {% if %}) inside it, \
         around the content.",
        "v-show does not count as a condition.",
        "",
    ),
    help(
        "admin.block-override.repeated",
        "Declare the override once and put the v-for (or {% for %}) inside it.",
        "",
        "",
    ),
    help(
        "admin.block-parent.conditional",
        "Render <sw-block-parent> unconditionally; to hide the parent content conditionally \
         wrap it in an element with the condition inside the override.",
        "",
        "",
    ),
    help(
        "admin.block-parent.repeated",
        "Render <sw-block-parent> once, outside the loop.",
        "",
        "",
    ),
    help(
        "admin.component.not-found",
        "Use the name of a registered component; a quick fix offers close names. A \
         component of the extension itself must be registered with Component.register() and \
         imported from the module's entry file.",
        "Only sw- and mt- tags are checked. Nothing is reported while the component index \
         is empty.",
        "",
    ),
    help(
        "admin.component.parent-not-found",
        "Pass the name of a registered component as the second argument of Component.extend().",
        "",
        "",
    ),
    help(
        "admin.component.override-not-found",
        "Move the change to the component that Shopware uses now, or correct the name; a quick \
         fix offers close names. Shopware ignores an override of a component that does not exist.",
        "Only names starting with sw- are checked, and only when the Administration sources of \
         Shopware are indexed.",
        "Suppress the finding if the extension also supports a Shopware version that has the \
         component, or if another extension that is not installed registers it.",
    ),
    help(
        "admin.component.registry-not-found",
        "Use the name of a registered component; a quick fix offers close names.",
        "Nothing is reported while the component index is empty.",
        "Guard an optional component with getComponentRegistry().has('name'); has() is not checked.",
    ),
    help(
        "admin.module.not-found",
        "Use the name of a registered module; a quick fix offers close names.",
        "Nothing is reported while the module index is empty.",
        "Guard an optional module with getModuleRegistry().has('name'); has() is not checked.",
    ),
    help(
        "admin.directive.not-found",
        "Correct the directive name; a quick fix offers the close registered name.",
        SPELLING,
        "",
    ),
    help(
        "admin.filter.not-found",
        "Use the name of a registered filter; a quick fix offers close names.",
        "Only Filter.getByName() calls are checked.",
        "",
    ),
    help(
        "admin.cms-element.not-found",
        "Use the name of a CMS element registered with registerCmsElement(); a quick fix \
         offers close names.",
        "The name property of a register call declares an element and is not checked.",
        "",
    ),
    help(
        "admin.cms-block.not-found",
        "Use the name of a CMS block registered with registerCmsBlock(); a quick fix offers \
         close names.",
        "The name property of a register call declares a block and is not checked.",
        "",
    ),
    help(
        "admin.component.block-not-found",
        "Correct the block name to one the parent component's template defines; a quick fix \
         offers the close name.",
        "In a Twig template, reported for a name close to a parent block, and once when the \
         component has none of the blocks, since Shopware then ignores the whole template. Other \
         names are not reported, since the template may define blocks of its own. An .override.vue file can't, so there every \
         unknown <sw-block extends> name is reported.",
        "",
    ),
    help(
        "admin.component.deprecated-block",
        "Override the block the deprecation note names instead. A block that only the \
         template branch without the feature flag of the next major has is removed with that \
         major: look in the new branch for the block that replaces it, and override both while \
         the extension supports both versions.",
        "Every block of a deprecated component is reported.",
        "",
    ),
    help(
        "admin.component.deprecated",
        "Use, override or extend the replacement the deprecation note names.",
        "In templates, from Shopware 6.7 the components replaced by Meteor are reported by \
         admin.twig.migration.* instead.",
        "",
    ),
    help(
        "admin.component.replaced-api",
        "Use what the message names. A quick fix renames or removes the attribute, turns the \
         label slot into a prop, or the <option> elements into the options prop.",
        "A mt-* component ignores the props, events and slots that only the sw-* component it \
         replaced had. Nothing is reported that the component of the project still has.",
        "",
    ),
    help(
        "admin.component.duplicate-binding",
        "Keep one binding. When both are equal, a quick fix removes the second one.",
        "Only the value of mt-* components is checked: v-model, model-value, checked and their \
         update events. Different spellings of one name count as the same.",
        "",
    ),
    help(
        "admin.component.missing-required-prop",
        "Pass the prop; a quick fix adds the attribute with a placeholder value.",
        "Not reported when the prop arrives through v-model, or when the tag has a v-bind \
         object that cannot be read statically.",
        "",
    ),
    help(
        "admin.component.unknown-prop",
        "Correct the prop name; a quick fix offers the close name.",
        "Reported only for a name close to a declared prop. HTML attributes, data-* and \
         aria-* fall through to the root element and are not checked.",
        "",
    ),
    help(
        "admin.component.unknown-event",
        "Correct the event name; a quick fix offers the close name.",
        "Reported only for a name close to a declared event. Native DOM events are not checked.",
        "",
    ),
    help(
        "admin.component.unknown-model",
        "Correct the v-model argument; a quick fix offers the close name.",
        "Reported only for a name close to a declared model.",
        "",
    ),
    help(
        "admin.component.unknown-slot",
        "Correct the slot name; a quick fix offers the close name.",
        "Reported only for a name close to a declared slot. Dynamic slot families such as \
         column-* are accepted.",
        "",
    ),
    help(
        "admin.component.unknown-slot-prop",
        "Use a prop the slot exposes; a quick fix offers close names.",
        "Not reported when the slot's props are not fully known, or when the whole scope \
         object is bound to one variable.",
        "",
    ),
    help(
        "admin.component.invalid-prop-value",
        "Use one of the values the prop accepts; a quick fix offers close ones.",
        "Only literal values of props with a closed set of values are checked.",
        "",
    ),
    help(
        "admin.component.static-prop-type",
        "Bind the value so it is read as an expression: write :prop=\"...\". A quick fix \
         adds the colon.",
        "String props, and boolean attributes without a value, are not reported.",
        "",
    ),
    help(
        "admin.component.bound-prop-type",
        "Pass a value of the type the prop expects.",
        "Only mismatches between whole categories are reported (a string for an Array \
         prop); nullable values and expressions of unknown type are not.",
        "",
    ),
    help(
        "admin.component.deprecated-prop",
        "Use the prop the deprecation note names.",
        "",
        "",
    ),
    help(
        "admin.component.model-not-assignable",
        "Bind v-model to something that can be assigned: a data property or a writable \
         computed property, not a literal or a call.",
        "",
        "",
    ),
    help(
        "admin.component.model-type",
        "Bind a value of the type the component's model expects.",
        "Not reported when the type of the expression is unknown.",
        "",
    ),
    help(
        "admin.component.unknown-instance-member",
        "Declare the member on the component (data, props, computed, methods, inject), or \
         correct its name; a quick fix offers close names.",
        "Names starting with $ are not checked, nor are components whose members cannot be \
         listed completely (object spreads, mixins that cannot be resolved).",
        "",
    ),
    help(
        "admin.component.unknown-super-member",
        "Name a method or computed property the overridden or extended component declares, or \
         drop the call when the component no longer has it; a quick fix offers close names.",
        "Not reported when the base component is not indexed or its members cannot be listed \
         completely (object spreads, unresolved mixins or parents), nor for names that are not \
         string literals.",
        "",
    ),
    help(
        "admin.component.unknown-template-member",
        "Correct the name to a member of the component; a quick fix offers the close name.",
        SPELLING,
        "",
    ),
    help(
        "admin.component.unknown-vue-member",
        "Use a property the value has; a quick fix offers close names.",
        "Not reported when the type of the value is not fully known.",
        "",
    ),
    help(
        "admin.component.deprecated-member",
        "Use the member the deprecation note names.",
        "",
        "",
    ),
    help(
        "admin.application-container.unknown-member",
        "Correct the service or factory name; a quick fix offers the close name.",
        SPELLING,
        "",
    ),
    help(
        "admin.shopware-context.unknown-member",
        "Correct the property name; a quick fix offers the close name.",
        SPELLING,
        "",
    ),
    help(
        "admin.shopware-utils.unknown-member",
        "Correct the helper name; a quick fix offers the close name.",
        SPELLING,
        "",
    ),
    help(
        "admin.event-bus.missing-payload",
        "Pass the payload the event declares as the second argument of emit().",
        "Only events declared in the typed EventBus event map are checked; events whose \
         payload may be undefined need none.",
        "",
    ),
    help(
        "admin.event-bus.missing-handler",
        "Pass a handler function as the second argument of on().",
        "Only events declared in the typed EventBus event map are checked.",
        "",
    ),
    help(
        "admin.event-bus.payload-type",
        "Pass a payload of the type the event declares.",
        "Not reported when the type of the argument is unknown.",
        "",
    ),
    help(
        "admin.event-bus.handler-type",
        "Pass a function as the handler.",
        "Not reported when the type of the argument is unknown.",
        "",
    ),
    help(
        "admin.module-route.not-found",
        "Use the name of a route a module registers (module name, a dot, the route key, for \
         example sw.product.detail); a quick fix offers close names.",
        "Nothing is reported while the route index is empty, nor for a name without a dot: \
         module routes always have one, and such a name is a route registered with the router \
         directly.",
        "",
    ),
    help(
        "admin.privilege.not-found",
        "Use a privilege key a privilege mapping registers (for example product.viewer); a \
         quick fix offers close names.",
        "Only acl.can() in templates is checked. Nothing is reported until the project \
         registers privileges of its own.",
        "",
    ),
    help(
        "admin.slot-syntax-deprecated",
        "Use <template #name=\"scope\"> in place of slot and slot-scope; a quick fix \
         rewrites the tag.",
        "slot on an element other than <template> is not reported.",
        "",
    )
    .url(UPGRADE_6_7_URL),
    help(
        "admin.api.route-not-found",
        "Correct the path, or declare the route in a controller with the api route scope. \
         The request goes to /api plus the path given to the HTTP client.",
        "Only paths below a segment starting with an underscore, such as /_action/, are \
         checked: the entity endpoints are generated. A path that is built at runtime, \
         apart from interpolations in a template string and getApiBasePath() of an \
         ApiService, is not checked, and neither are test files.",
        "",
    ),
    help(
        "admin.api.route-method",
        "Call the HTTP client method the route declares in methods, or add the method to \
         the route.",
        "A route without methods answers every one.",
        "",
    ),
    help(
        "admin.import.core-source",
        "Take the class or service from the global Shopware object instead of importing \
         the core file.",
        "",
        "",
    ),
    help(
        "admin.locale.manual-registration",
        "Remove the duplicate Locale.extend call and any unused import. Shopware loads the matching JSON file from the snippet directory.",
        "Only top-level calls with a matching literal locale and relative default import are checked, from Shopware 6.1. Runtime dictionaries and unknown versions are skipped.",
        "Suppress the call if the explicit registration is required by a custom loader.",
    )
    .url(STORE_REVIEW_URL),
    help(
        "admin.component.console-only-catch",
        "Show the user a failure notification, recover from the error or propagate it to the caller.",
        "Checks a single console.warn or console.error in a catch block or a Promise catch callback. Handlers with other statements are skipped.",
        "Suppress an intentional logging-only handler.",
    )
    .url(STORE_REVIEW_URL),
    help(
        "admin.component.legacy-unmount",
        "Rename beforeDestroy to beforeUnmount and destroyed to unmounted in a registered Vue 3 component.",
        "Requires a minimum Shopware target of 6.7. Compatibility pairs that already declare the new hook are skipped.",
        "Keep the older hook for supported Vue 2 versions or suppress it for a compatibility adapter.",
    )
    .url(UPGRADE_6_7_URL),
    help(
        "admin.component.inline-lifecycle",
        "Move initialization into a component method such as createdComponent or mountedComponent and delegate to it so extensions can override it.",
        "Empty hooks and hooks that delegate directly to a component method are left alone.",
        "Suppress the hook if its logic must stay inline.",
    )
    .url(STORE_REVIEW_URL),
    help(
        "admin.privilege.route-mismatch",
        "Compare the route’s _acl entry with the extension’s Administration grants. Correct the spelling or register the intended permission.",
        "Only a unique nearby local grant with the same prefix and operation is suggested. A known permission from another extension is accepted.",
        "Suppress the finding if another service supplies the permission at runtime.",
    )
    .url(STORE_REVIEW_URL),
    help(
        "admin.module.snippets-import",
        "Keep translations in a directory named snippet. Remove duplicate entries and unused imports.",
        "Checks the module snippets option. From Shopware 6.1 it also checks top-level \
         component registrations that map a locale directly to its matching snippet import. \
         Extensionless imports require indexed JSON translations.",
        "Keep custom dictionaries and suppress intentional duplicates.",
    )
    .url(STORE_REVIEW_URL),
    help(
        "admin.component.extension-manager-override",
        "Remove the override. The Store rejects extensions that change the Extension Manager.",
        "",
        "",
    )
    .url(STORE_REVIEW_URL),
    help(
        "admin.state.deprecated",
        "Read and change the Pinia store through Shopware.Store.get(). A quick fix rewrites \
         State.commit('store/action', ...) and mapState()/mapGetters() with literal names; \
         check that the store has the action or property before applying it.",
        "Reported from Shopware 6.7 on. A mapState() mapping through a function is reported \
         without a quick fix.",
        "",
    )
    .url(UPGRADE_6_7_URL),
    help(
        "admin.component.undeclared-emit",
        "List the event in the emits option of the component; a quick fix adds it for an \
         event emitted in the script.",
        "Reported from Shopware 6.7 on, and only for a literal event name. Events declared \
         by a parent component or a mixin count. A component whose parent or mixins are not \
         indexed is not checked.",
        "",
    )
    .url(UPGRADE_6_7_URL),
    help(
        "admin.component.sync-registration",
        "Export the configuration from the component's file and register it with \
         () => import('./component') in the file that imports it. A quick fix does both when \
         the file holds nothing but the component and a file above it imports it.",
        "Reported from Shopware 6.5 on, for register() and extend() calls whose configuration \
         and imported Twig templates add up to 4 KB or more. A smaller component is not worth \
         a request of its own. Component.override() is left alone, because Shopware indexes \
         the template blocks of an override at registration only when it gets an object, and \
         so is a configuration imported from another file.",
        "Components marked with Component.markComponentAsSync() in the same file are skipped; \
         suppress the registration of any other component that has to load on boot.",
    )
    .url(UPGRADE_6_5_URL),
    help(
        "admin.vue-i18n.tc-deprecated",
        "Call $t(), which handles pluralization. A quick fix renames the call and moves named \
         parameters and a locale to where $t() expects them.",
        "Where the code still has to run below Shopware 6.7, only calls with just the key are \
         reported. There is no quick fix when the third argument is a variable, because it may \
         hold named parameters or a locale.",
        "",
    )
    .url(UPGRADE_6_7_URL),
    help(
        "admin.vue-i18n.legacy-argument-order",
        "Pass the named parameters before the plural count: $t(key, named, plural). A quick \
         fix swaps them.",
        "Reported from Shopware 6.7 on. Shopware 6.9 stops accepting the old order.",
        "",
    )
    .url(UPGRADE_6_7_URL),
    migration!("alert", "sw-alert", "mt-banner"),
    migration!("button", "sw-button", "mt-button"),
    migration!("card", "sw-card", "mt-card"),
    migration!("checkbox-field", "sw-checkbox-field", "mt-checkbox"),
    migration!("colorpicker", "sw-colorpicker", "mt-colorpicker"),
    migration!("datepicker", "sw-datepicker", "mt-datepicker"),
    migration!("email-field", "sw-email-field", "mt-email-field"),
    migration!("icon", "sw-icon", "mt-icon"),
    migration!("loader", "sw-loader", "mt-loader"),
    migration!("number-field", "sw-number-field", "mt-number-field"),
    migration!("password-field", "sw-password-field", "mt-password-field"),
    migration!("popover", "sw-popover", "mt-floating-ui"),
    migration!("progress-bar", "sw-progress-bar", "mt-progress-bar"),
    migration!("select-field", "sw-select-field", "mt-select"),
    migration!("skeleton-bar", "sw-skeleton-bar", "mt-skeleton-bar"),
    migration!("switch-field", "sw-switch-field", "mt-switch"),
    migration!("text-field", "sw-text-field", "mt-text-field"),
    migration!("textarea-field", "sw-textarea-field", "mt-textarea"),
    migration!("url-field", "sw-url-field", "mt-url-field"),
    help(
        "admin.twig.migration.empty-state",
        "Replace sw-empty-state with mt-empty-state. The quick fix \"Migrate sw-empty-state to \
         mt-empty-state\" passes the icon and description of the module where the old component \
         fell back to them. mt-empty-state shows the description as text, so check texts that \
         have HTML in them.",
        "A hint while the extension supports releases before Shopware 6.7.1, which do not have \
         mt-empty-state. An icon slot with anything but an icon, or markup in the default slot, \
         is reported without a quick fix.",
        "",
    ),
    help(
        "admin.twig.migration.radio-field",
        "Replace sw-radio-field with mt-radio-group-root and an item for each option. The quick \
         fix \"Migrate sw-radio-field to mt-radio-group-root\" writes the items in a loop over \
         the options. An item shows no help text, and only mt-radio-group-card-item shows the \
         description of an option, so check --fix leaves this one to you.",
        "A hint while the extension supports releases before Shopware 6.7.18, which do not have \
         all of the new components. Slots, inheritance props and fields in a loop are reported \
         without a quick fix.",
        "",
    ),
];
