//! Rule help for Shopware DAL, App Script, snippet and Twig versioning rules.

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
        url: "",
    }
}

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

pub(crate) const PROJECT: &[RuleHelp] = &[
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
        "app_script.deprecated-field",
        "Use the replacement named in the warning; without one, remove the field from the criteria. The quick fix renames the field when the replacement holds the same kind of value.",
        "Reads the Deprecated flag of the entity definitions in the installed Shopware version. Only literal paths on known repository or store entities are checked. The fix is not offered for fields and includes, because the script reads those fields from the result by name.",
        "Suppress the warning while the app has to support Shopware versions without the replacement.",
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
        "shopware.dal.deprecated-field",
        "Use the replacement named in the warning; without one, remove the field from the criteria. The quick fix renames the field when the replacement holds the same kind of value.",
        "Reads the Deprecated flag of the entity definitions in the installed Shopware version, for the same paths as shopware.dal.unknown-field. Shown as a hint without a fix while the extension supports Shopware versions older than the deprecation, which lack the replacement. The fix is not offered in addFields, because the code reads those fields from the result by name.",
        "",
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
        "shopware.theme.deprecated-text",
        "Move the texts into the theme's Administration snippets under the keys the theme manager builds: sw-theme.<theme>.<tab>.<block>.<section>.<field>.label. The quick fix writes the snippet files and removes the texts from theme.json, as bin/console theme:migrate-translations <theme> --strip does. Texts a snippet file already has win.",
        "Only reported when every Shopware version the theme supports is 6.7.1 or newer: older ones show the texts of theme.json. The label of a block or section without a field has no key and is not reported. The fix is not offered when the theme's technical name or a theme it inherits from is unknown.",
        "",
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
        "twig.block.deprecated",
        "Override the block the upstream deprecation note names instead; the deprecated \
         block is removed with the version in the note.",
        "",
        "",
    ),
    help(
        "twig.block.missing",
        "No parent template has the block, usually because a Shopware update removed, renamed \
         or moved it. Move the content to a block the parent has. Delete the override only when no \
         Shopware version the extension supports has the block.",
        "Blocks nested in another block are new blocks and not reported, nor are overrides \
         whose parents are not all in the project or are computed at runtime. Overrides with a \
         versioning comment are reported as twig.versioning.original_missing.",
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
        "Blocks without a versioning comment are reported as twig.block.missing.",
        "",
    ),
];
