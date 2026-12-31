//! TypeScript type resolution on AdminComponentIndexer.

use std::cell::RefCell;

use crate::*;

/// Seen-set shared by one recursive type resolution.
pub(crate) type TypeSeen = RefCell<HashSet<String>>;

/// Removes a key from the seen set when dropped.
pub(crate) struct SeenGuard<'a> {
    seen: &'a TypeSeen,
    key: String,
}

impl<'a> SeenGuard<'a> {
    /// `None` when `key` is already being resolved.
    pub(crate) fn enter(seen: &'a TypeSeen, key: String) -> Option<Self> {
        if !seen.borrow_mut().insert(key.clone()) {
            return None;
        }
        Some(Self { seen, key })
    }
}

impl Drop for SeenGuard<'_> {
    fn drop(&mut self) {
        self.seen.borrow_mut().remove(&self.key);
    }
}

impl AdminComponentIndexer {
    /// Resolves a structural TypeScript expression in the lexical import
    /// context of `context_path`.
    pub fn resolve_vue_type(
        &self,
        type_expression: &str,
        context_path: &str,
        live_files: &[AdminTypeFile],
    ) -> IndexResult<VueTypeShape> {
        let overlays = self.live_type_file_overlays(live_files);
        let seen = TypeSeen::default();
        self.resolve_vue_type_in(
            type_expression.trim(),
            context_path,
            &seen,
            &HashMap::new(),
            &overlays,
        )
    }

    /// Resolves callable `defineEmits` signatures from local or imported
    /// declarations.
    pub fn resolve_vue_events(
        &self,
        type_expression: &str,
        context_path: &str,
        live_files: &[AdminTypeFile],
    ) -> IndexResult<Vec<VueComponentEvent>> {
        let overlays = self.live_type_file_overlays(live_files);
        let seen = TypeSeen::default();
        self.resolve_vue_events_impl(
            type_expression.trim(),
            context_path,
            &seen,
            &HashMap::new(),
            &overlays,
        )
    }
}

#[allow(dead_code)]
pub(crate) fn admin_type_file_overlays(files: &[AdminTypeFile]) -> HashMap<String, AdminTypeFile> {
    let mut result = HashMap::with_capacity(files.len());
    for file in files {
        if file.file_path.is_empty() {
            continue;
        }
        result.insert(filepath::clean(&file.file_path), file.clone());
    }
    result
}

impl AdminComponentIndexer {
    pub(crate) fn resolve_vue_events_impl(
        &self,
        type_expression: &str,
        context_path: &str,
        seen: &TypeSeen,
        substitutions: &HashMap<String, String>,
        live_files: &HashMap<String, AdminTypeFile>,
    ) -> IndexResult<Vec<VueComponentEvent>> {
        let substituted = substitute_admin_type(type_expression, substitutions);
        let value = trim_admin_type_parentheses(substituted.trim());
        if value.is_empty() {
            return Ok(Vec::new());
        }
        for wrapper in ["Readonly", "Partial", "Required", "NonNullable"] {
            if let Some(inner) = admin_type_generic_inner(value, wrapper) {
                return self.resolve_vue_events_impl(
                    &inner,
                    context_path,
                    seen,
                    substitutions,
                    live_files,
                );
            }
        }
        for separator in *b"|&" {
            let branches = split_admin_type_top_level(value, separator);
            if branches.len() > 1 {
                let mut result = Vec::new();
                for branch in &branches {
                    for event in self.resolve_vue_events_impl(
                        branch,
                        context_path,
                        seen,
                        substitutions,
                        live_files,
                    )? {
                        append_component_event(&mut result, event);
                    }
                }
                return Ok(result);
            }
        }
        let (name, arguments) = parse_admin_named_type(value);
        if name.is_empty() {
            return Ok(Vec::new());
        }
        let key = format!(
            "{}\x00events\x00{}\x00{}",
            filepath::clean(context_path),
            name,
            arguments.join("\x00")
        );
        let Some(_guard) = SeenGuard::enter(seen, key) else {
            return Ok(Vec::new());
        };
        let Some((declaration, declaration_context)) =
            self.resolve_admin_type_declaration(context_path, &name, live_files)?
        else {
            return Ok(Vec::new());
        };
        let mut local_substitutions = substitutions.clone();
        for (parameter_index, parameter) in declaration.parameters.iter().enumerate() {
            if let Some(argument) = arguments.get(parameter_index) {
                local_substitutions.insert(
                    parameter.clone(),
                    substitute_admin_type(argument, substitutions),
                );
            }
        }
        let mut result = declaration.call_events.clone();
        for event in &mut result {
            event.type_ = substitute_admin_type(&event.type_, &local_substitutions);
        }
        for parent in &declaration.extends {
            for event in self.resolve_vue_events_impl(
                parent,
                &declaration_context,
                seen,
                &local_substitutions,
                live_files,
            )? {
                append_component_event(&mut result, event);
            }
        }
        if !declaration.alias.is_empty() {
            for event in self.resolve_vue_events_impl(
                &declaration.alias,
                &declaration_context,
                seen,
                &local_substitutions,
                live_files,
            )? {
                append_component_event(&mut result, event);
            }
        }
        Ok(result)
    }

    /// Resolves a type with a caller-owned seen set.
    pub(crate) fn resolve_vue_type_impl(
        &self,
        type_expression: &str,
        context_path: &str,
        seen: &mut HashSet<String>,
        substitutions: &HashMap<String, String>,
        live_files: &HashMap<String, AdminTypeFile>,
    ) -> IndexResult<VueTypeShape> {
        let shared = TypeSeen::new(std::mem::take(seen));
        let result = self.resolve_vue_type_in(
            type_expression,
            context_path,
            &shared,
            substitutions,
            live_files,
        );
        *seen = shared.into_inner();
        result
    }

    pub(crate) fn resolve_vue_type_in(
        &self,
        type_expression: &str,
        context_path: &str,
        seen: &TypeSeen,
        substitutions: &HashMap<String, String>,
        live_files: &HashMap<String, AdminTypeFile>,
    ) -> IndexResult<VueTypeShape> {
        let resolver = VueTypeResolver {
            index: self,
            context_path: context_path.to_owned(),
            seen,
            substitutions: substitutions.clone(),
            live_files,
        };
        resolver.resolve(type_expression)
    }
}

fn member(name: &str, type_: &str) -> TwigVueMember {
    TwigVueMember {
        name: name.to_owned(),
        type_: type_.to_owned(),
        ..Default::default()
    }
}

fn first_argument_or(arguments: &[String], index: usize, fallback: &str) -> String {
    match arguments.get(index) {
        Some(argument) if !argument.trim().is_empty() => argument.trim().to_owned(),
        _ => fallback.to_owned(),
    }
}

pub(crate) fn admin_javascript_builtin_shape(
    type_expression: &str,
    name: &str,
    arguments: &[String],
) -> Option<VueTypeShape> {
    let t = type_expression;
    let members = match name {
        "string" | "String" => vec![
            member("length", "number"),
            member("charAt", "(index: number) => string"),
            member("endsWith", "(search: string) => boolean"),
            member("includes", "(search: string) => boolean"),
            member(
                "replace",
                "(search: string | RegExp, replacement: string) => string",
            ),
            member("slice", "(start?: number, end?: number) => string"),
            member("split", "(separator: string | RegExp) => string[]"),
            member("startsWith", "(search: string) => boolean"),
            member("substring", "(start: number, end?: number) => string"),
            member("toLowerCase", "() => string"),
            member("toUpperCase", "() => string"),
            member("trim", "() => string"),
        ],
        "number" | "Number" => vec![
            member("toFixed", "(digits?: number) => string"),
            member("toLocaleString", "() => string"),
            member("toString", "(radix?: number) => string"),
            member("valueOf", "() => number"),
        ],
        "boolean" | "Boolean" => vec![
            member("toString", "() => string"),
            member("valueOf", "() => boolean"),
        ],
        "Function" => vec![
            member("apply", "(thisArg: unknown, args?: unknown[]) => unknown"),
            member("bind", "(thisArg: unknown, ...args: unknown[]) => Function"),
            member("call", "(thisArg: unknown, ...args: unknown[]) => unknown"),
            member("length", "number"),
            member("name", "string"),
            member("toString", "() => string"),
        ],
        "Array" | "ReadonlyArray" => {
            let element = if arguments.len() == 1 && !arguments[0].trim().is_empty() {
                arguments[0].trim().to_owned()
            } else {
                "unknown".to_owned()
            };
            // What a callback receives types its parameters, too.
            let callback =
                |result: &str| format!("(value: {element}, index: number, array: {t}) => {result}");
            let predicate = callback("boolean");
            let reducer = format!(
                "(accumulator: unknown, value: {element}, index: number, array: {t}) => unknown"
            );
            let compare = format!("(compare?: (a: {element}, b: {element}) => number) => {t}");
            vec![
                member("at", &format!("(index: number) => {element} | undefined")),
                member("concat", &format!("(...items: unknown[]) => {t}")),
                member("every", &format!("(predicate: {predicate}) => boolean")),
                member("filter", &format!("(predicate: {predicate}) => {t}")),
                member(
                    "find",
                    &format!("(predicate: {predicate}) => {element} | undefined"),
                ),
                member("findIndex", &format!("(predicate: {predicate}) => number")),
                member(
                    "findLast",
                    &format!("(predicate: {predicate}) => {element} | undefined"),
                ),
                member(
                    "findLastIndex",
                    &format!("(predicate: {predicate}) => number"),
                ),
                member(
                    "flatMap",
                    &format!("(callback: {}) => Array<unknown>", callback("unknown")),
                ),
                member(
                    "forEach",
                    &format!("(callback: {}) => void", callback("void")),
                ),
                member("indexOf", &format!("(value: {element}) => number")),
                member("includes", &format!("(value: {element}) => boolean")),
                member("join", "(separator?: string) => string"),
                member("length", "number"),
                member(
                    "map",
                    &format!("(callback: {}) => Array<unknown>", callback("unknown")),
                ),
                member("pop", &format!("() => {element} | undefined")),
                member("push", &format!("(...items: {element}[]) => number")),
                member(
                    "reduce",
                    &format!("(callback: {reducer}, initialValue?: unknown) => unknown"),
                ),
                member(
                    "reduceRight",
                    &format!("(callback: {reducer}, initialValue?: unknown) => unknown"),
                ),
                member("reverse", &format!("() => {t}")),
                member("shift", &format!("() => {element} | undefined")),
                member("slice", &format!("(start?: number, end?: number) => {t}")),
                member("some", &format!("(predicate: {predicate}) => boolean")),
                member("sort", &compare),
                member(
                    "splice",
                    &format!("(start: number, deleteCount?: number, ...items: {element}[]) => {t}"),
                ),
                member("toSorted", &compare),
                member("unshift", &format!("(...items: {element}[]) => number")),
            ]
        }
        "Set" | "ReadonlySet" => {
            let value = first_argument_or(arguments, 0, "unknown");
            vec![
                member("add", &format!("(value: {value}) => {t}")),
                member("clear", "() => void"),
                member("delete", &format!("(value: {value}) => boolean")),
                member(
                    "forEach",
                    &format!("(callback: (value: {value}) => void) => void"),
                ),
                member("has", &format!("(value: {value}) => boolean")),
                member("size", "number"),
            ]
        }
        // Record keys are dynamic: no safe named completion members.
        "Record" => Vec::new(),
        "Map" | "ReadonlyMap" => {
            let key = first_argument_or(arguments, 0, "unknown");
            let value = first_argument_or(arguments, 1, "unknown");
            vec![
                member("clear", "() => void"),
                member("delete", &format!("(key: {key}) => boolean")),
                member(
                    "forEach",
                    &format!("(callback: (value: {value}, key: {key}) => void) => void"),
                ),
                member("get", &format!("(key: {key}) => {value} | undefined")),
                member("has", &format!("(key: {key}) => boolean")),
                member("set", &format!("(key: {key}, value: {value}) => {t}")),
                member("size", "number"),
            ]
        }
        "Emitter" => {
            let events = first_argument_or(arguments, 0, "Record<string | symbol, unknown>");
            vec![
                member("all", &format!("Map<keyof {events}, Function[]>")),
                member(
                    "emit",
                    &format!("(type: keyof {events}, event?: unknown) => void"),
                ),
                member(
                    "off",
                    &format!("(type: keyof {events}, handler?: Function) => void"),
                ),
                member(
                    "on",
                    &format!("(type: keyof {events}, handler: Function) => void"),
                ),
            ]
        }
        "Promise" | "PromiseLike" => {
            let result = if arguments.len() == 1 && !arguments[0].trim().is_empty() {
                arguments[0].trim().to_owned()
            } else {
                "unknown".to_owned()
            };
            vec![
                member(
                    "then",
                    &format!("(onFulfilled: (value: {result}) => unknown) => Promise<unknown>"),
                ),
                member(
                    "catch",
                    &format!("(onRejected: Function) => Promise<{result}>"),
                ),
                member(
                    "finally",
                    &format!("(onFinally: Function) => Promise<{result}>"),
                ),
            ]
        }
        _ => return None,
    };
    // Built-ins have a broader version-dependent surface: never complete.
    Some(VueTypeShape {
        type_: type_expression.to_owned(),
        members,
        complete: false,
    })
}

fn short_type_name(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(_, short)| short)
}

pub(crate) fn admin_named_string_generic(
    name: &str,
    arguments: &[String],
    wanted: &str,
) -> Option<String> {
    if arguments.len() != 1 || short_type_name(name) != wanted {
        return None;
    }
    let value = admin_type_string_literal(&arguments[0]);
    (!value.is_empty()).then_some(value)
}

/// Shopware's search criteria. The class is part of an npm package that a
/// project without a built Administration doesn't have.
pub(crate) fn admin_criteria_shape(type_expression: &str) -> VueTypeShape {
    VueTypeShape {
        type_: type_expression.to_owned(),
        members: vec![
            member("addAggregation", "(aggregation: Aggregation) => Criteria"),
            member("addAssociation", "(path: string) => Criteria"),
            member("addFields", "(...field: string[]) => Criteria"),
            member("addFilter", "(filter: SingleFilter) => Criteria"),
            member("addGroupField", "(groupField: GroupField) => Criteria"),
            member("addGrouping", "(field: string) => Criteria"),
            member("addIncludes", "(include: Include) => Criteria"),
            member("addPostFilter", "(filter: SingleFilter) => Criteria"),
            member(
                "addQuery",
                "(filter: SingleFilter, score: number, scoreField?: string | null) => Criteria",
            ),
            member("addSorting", "(sorting: Sorting) => Criteria"),
            member("aggregations", "Aggregation[]"),
            member("associations", "Association[]"),
            member("fields", "string[]"),
            member("filters", "SingleFilter[]"),
            member("getAssociation", "(path: string) => Criteria"),
            member(
                "getAssociationCriteria",
                "(part: string) => Criteria | null",
            ),
            member("getCriteriaData", "() => object"),
            member("getLimit", "() => number"),
            member("getPage", "() => number"),
            member("getTitle", "() => string | null"),
            member("groupFields", "GroupField[]"),
            member("grouping", "string[]"),
            member("ids", "string[]"),
            member("includes", "Include | null"),
            member("limit", "number | null"),
            member("page", "number | null"),
            member("parse", "() => RequestParams"),
            member("postFilter", "SingleFilter[]"),
            member("queries", "Query[]"),
            member("setIds", "(ids: string[]) => Criteria"),
            member("setLimit", "(limit: number) => Criteria"),
            member("setPage", "(page: number) => Criteria"),
            member("setTerm", "(term: string) => Criteria"),
            member("setTitle", "(title: string) => Criteria"),
            member("setTotalCountMode", "(mode: TotalCountMode) => Criteria"),
            member("sortings", "Sorting[]"),
            member("term", "string | null"),
            member("title", "string | null"),
            member("totalCountMode", "TotalCountMode | null"),
        ],
        complete: false,
    }
}

pub(crate) fn admin_repository_shape(type_expression: &str, entity_name: &str) -> VueTypeShape {
    let entity = format!("Entity<'{entity_name}'>");
    let collection = format!("EntityCollection<'{entity_name}'>");
    VueTypeShape {
        type_: type_expression.to_owned(),
        members: vec![
            member(
                "assign",
                "(id: string, context?: apiContext) => Promise<unknown>",
            ),
            member(
                "clone",
                "(entityId: string, behavior: object, context?: apiContext) => Promise<unknown>",
            ),
            member(
                "create",
                &format!("(context?: apiContext, id?: string | null) => {entity}"),
            ),
            member(
                "createVersion",
                "(entityId: string, context?: apiContext, versionId?: string | null, versionName?: string | null) => Promise<apiContext>",
            ),
            member(
                "delete",
                "(id: string, context?: apiContext) => Promise<unknown>",
            ),
            member(
                "deleteVersion",
                "(entityId: string, versionId: string, context?: apiContext) => Promise<unknown>",
            ),
            member("discard", &format!("(entity: {entity}) => void")),
            member("entityName", &format!("'{entity_name}'")),
            member(
                "get",
                &format!(
                    "(id: string, context?: apiContext, criteria?: Criteria | null) => Promise<{entity} | null>"
                ),
            ),
            member("hasChanges", &format!("(entity: {entity}) => boolean")),
            member(
                "iterateIds",
                "(criteria: Criteria, callback: Function, context?: apiContext) => Promise<unknown>",
            ),
            member(
                "mergeVersion",
                "(versionId: string, context?: apiContext) => Promise<unknown>",
            ),
            member("route", "string"),
            member("schema", "EntityDefinition"),
            member(
                "save",
                &format!("(entity: {entity}, context?: apiContext) => Promise<void | unknown>"),
            ),
            member(
                "saveAll",
                &format!("(entities: {collection}, context?: apiContext) => Promise<unknown>"),
            ),
            member(
                "search",
                &format!("(criteria: Criteria, context?: apiContext) => Promise<{collection}>"),
            ),
            member(
                "searchIds",
                "(criteria: Criteria, context?: apiContext) => Promise<IdSearchResult>",
            ),
            member(
                "sync",
                &format!("(entities: {collection}, context?: apiContext) => Promise<unknown>"),
            ),
            member(
                "syncDeleted",
                "(ids: string[], context?: apiContext) => Promise<void>",
            ),
        ],
        // Repository decorators can add runtime methods.
        complete: false,
    }
}

impl AdminComponentIndexer {
    pub(crate) fn resolve_admin_store_type(
        &self,
        type_expression: &str,
        store_name: &str,
    ) -> IndexResult<VueTypeShape> {
        let mut result = VueTypeShape {
            type_: type_expression.to_owned(),
            ..Default::default()
        };
        for store in self.get_store(store_name)? {
            for store_member in &store.members {
                let addition = [TwigVueMember {
                    name: store_member.name.clone(),
                    type_: store_member.type_.clone(),
                    definition_path: store_member.file_path.clone(),
                    definition_line: store_member.line,
                    ..Default::default()
                }];
                result.members = merge_twig_vue_members(&result.members, &addition);
            }
        }
        // Pinia adds plugin/runtime members and permits store augmentation.
        result.complete = false;
        Ok(result)
    }
}

/// The entity of an `Entity<'name'>` or `EntityCollection<'name'>`
/// generic: `(entity_name, collection)`.
pub(crate) fn admin_entity_generic(name: &str, arguments: &[String]) -> Option<(String, bool)> {
    if arguments.len() != 1 {
        return None;
    }
    let collection = match short_type_name(name) {
        "Entity" => false,
        "EntityCollection" => true,
        _ => return None,
    };
    let entity_name = admin_type_string_literal(&arguments[0]);
    if entity_name.is_empty() {
        return None;
    }
    Some((entity_name, collection))
}

impl AdminComponentIndexer {
    /// Maps `Entity<'technical_name'>` to the generated EntitySchema
    /// interface, merged across augmenting files, or to the PHP definition
    /// when nothing was generated.
    pub(crate) fn resolve_admin_entity_type(
        &self,
        type_expression: &str,
        entity_name: &str,
        context_path: &str,
        seen: &TypeSeen,
        live_files: &HashMap<String, AdminTypeFile>,
    ) -> IndexResult<VueTypeShape> {
        let mut result = VueTypeShape {
            type_: type_expression.to_owned(),
            ..Default::default()
        };
        if entity_name.is_empty() {
            return Ok(result);
        }
        let Some(_guard) = SeenGuard::enter(seen, format!("entity\x00{entity_name}")) else {
            return Ok(result);
        };
        let files = self.all_admin_type_files(live_files)?;
        let mut found = false;
        let mut complete = true;
        for file in &files {
            for declaration in &file.declarations {
                if declaration.name != entity_name || !declaration.interface {
                    continue;
                }
                found = true;
                result.members = merge_twig_vue_members(&result.members, &declaration.members);
                for parent in &declaration.extends {
                    let shape = self.resolve_vue_type_in(
                        parent,
                        &file.file_path,
                        seen,
                        &HashMap::new(),
                        live_files,
                    )?;
                    result.members = merge_twig_vue_members(&shape.members, &result.members);
                    complete = complete && shape.complete;
                }
            }
        }
        if !found {
            result.members = self.schema_entity_members(entity_name)?;
            if result.members.is_empty() {
                return Ok(result);
            }
            complete = false;
        }
        result.members = merge_twig_vue_members(
            &result.members,
            &admin_entity_runtime_members(type_expression, context_path),
        );
        result.complete = complete;
        Ok(result)
    }
}

pub(crate) fn admin_entity_runtime_members(
    type_expression: &str,
    context_path: &str,
) -> Vec<TwigVueMember> {
    let t = type_expression;
    [
        ("_draft", t.to_owned()),
        ("_entityName", "string".to_owned()),
        ("_isDirty", "boolean".to_owned()),
        ("_isNew", "boolean".to_owned()),
        ("_origin", t.to_owned()),
        ("__identifier__", "() => string".to_owned()),
        ("getDraft", format!("() => {t}")),
        ("getEntityName", "() => string".to_owned()),
        ("getIsDirty", "() => boolean".to_owned()),
        ("getOrigin", format!("() => {t}")),
        ("isNew", "() => boolean".to_owned()),
        ("markAsNew", "() => void".to_owned()),
    ]
    .into_iter()
    .map(|(name, type_)| TwigVueMember {
        name: name.to_owned(),
        type_,
        definition_path: context_path.to_owned(),
        ..Default::default()
    })
    .collect()
}

pub(crate) fn admin_entity_collection_shape(
    type_expression: &str,
    entity_name: &str,
) -> VueTypeShape {
    let entity = format!("Entity<'{entity_name}'>");
    let array_type = format!("Array<{entity}>");
    let array_shape =
        admin_javascript_builtin_shape(&array_type, "Array", std::slice::from_ref(&entity))
            .unwrap_or_default();
    let additions = vec![
        member("__identifier__", "() => string"),
        member("add", &format!("(entity: {entity}) => void")),
        member(
            "addAt",
            &format!("(entity: {entity}, index: number) => void"),
        ),
        member("aggregations", "Record<string, unknown> | null"),
        member("context", "Record<string, unknown>"),
        member("criteria", "Criteria | null"),
        member("entity", &format!("'{entity_name}'")),
        member("first", &format!("() => {entity} | null")),
        member("get", &format!("(id: string) => {entity} | null")),
        member("getAt", &format!("(index: number) => {entity} | null")),
        member("getIds", "() => string[]"),
        member("has", "(id: string) => boolean"),
        member("last", &format!("() => {entity} | null")),
        member("length", "number"),
        member(
            "moveItem",
            &format!("(from: number, to: number) => {entity} | null"),
        ),
        member("remove", "(id: string) => boolean"),
        member("source", "string"),
        member("total", "number | null"),
    ];
    VueTypeShape {
        type_: type_expression.to_owned(),
        members: merge_twig_vue_members(&array_shape.members, &additions),
        // EntityCollection extends Array, whose full surface is not listed.
        complete: false,
    }
}

impl AdminComponentIndexer {
    /// The declaration and the path of its declaring file; `None` when not
    /// found.
    pub(crate) fn resolve_admin_type_declaration(
        &self,
        context_path: &str,
        name: &str,
        live_files: &HashMap<String, AdminTypeFile>,
    ) -> IndexResult<Option<(AdminTypeDeclaration, String)>> {
        if let Some(type_file) = self.admin_type_file_for_resolution(context_path, live_files)? {
            if let Some(declaration) = admin_type_declaration_named(&type_file, name) {
                return Ok(Some((declaration.clone(), context_path.to_owned())));
            }
            for type_import in &type_file.imports {
                if type_import.local_name != name {
                    continue;
                }
                for candidate in admin_type_import_candidates(context_path, &type_import.source) {
                    let Some(imported_file) =
                        self.admin_type_file_for_resolution(&candidate, live_files)?
                    else {
                        continue;
                    };
                    let mut imported_name = type_import.imported_name.as_str();
                    if imported_name == "default" {
                        if let Some(declaration) = admin_type_default_declaration(&imported_file) {
                            return Ok(Some((declaration.clone(), candidate)));
                        }
                        imported_name = name;
                    }
                    if let Some(declaration) =
                        admin_type_declaration_named(&imported_file, imported_name)
                    {
                        return Ok(Some((declaration.clone(), candidate)));
                    }
                }
            }
        }

        // Ambient/global declarations: resolve only a unique declaration.
        let files = self.all_admin_type_files(live_files)?;
        let mut matched: Option<(AdminTypeDeclaration, String)> = None;
        for candidate in &files {
            if let Some(declaration) = admin_type_declaration_named(candidate, name)
                .filter(|declaration| !declaration.module_value)
            {
                if matched.is_some() {
                    return Ok(None);
                }
                matched = Some((declaration.clone(), candidate.file_path.clone()));
            }
        }
        Ok(matched)
    }

    #[cfg(test)]
    pub(crate) fn admin_type_file(&self, file_path: &str) -> IndexResult<Option<AdminTypeFile>> {
        Ok(self
            .admin_type_file_ref(file_path)?
            .map(|file| file.clone()))
    }

    /// The persisted type file of `file_path` without copying it.
    pub(crate) fn admin_type_file_ref(
        &self,
        file_path: &str,
    ) -> IndexResult<Option<AdminTypeFileRef<'static>>> {
        if file_path.is_empty() {
            return Ok(None);
        }
        let values = self
            .type_index
            .get_values_by_path_view(&filepath::clean(file_path))?;
        Ok((!values.is_empty()).then_some(AdminTypeFileRef::Stored(values)))
    }

    pub(crate) fn admin_type_file_for_resolution<'a>(
        &self,
        file_path: &str,
        live_files: &'a HashMap<String, AdminTypeFile>,
    ) -> IndexResult<Option<AdminTypeFileRef<'a>>> {
        let cleaned = filepath::clean(file_path);
        if let Some(file) = live_files.get(&cleaned) {
            return Ok(Some(AdminTypeFileRef::Live(file)));
        }
        self.admin_type_file_ref(&cleaned)
    }

    /// Every persisted type file shadowed by open-document overlays, without
    /// copying the persisted catalog.
    pub(crate) fn all_admin_type_files<'a>(
        &self,
        live_files: &'a HashMap<String, AdminTypeFile>,
    ) -> IndexResult<AdminTypeFiles<'a>> {
        let stored = self.type_index.get_all_values_view()?;
        if live_files.is_empty() {
            return Ok(AdminTypeFiles {
                stored,
                shadowed: Vec::new(),
                overlays: Vec::new(),
            });
        }
        let mut shadowed = vec![false; stored.len()];
        let mut seen = HashSet::with_capacity(stored.len());
        for (index, file) in stored.iter().enumerate() {
            let path = filepath::clean(&file.file_path);
            if live_files.contains_key(&path) {
                shadowed[index] = true;
                continue;
            }
            seen.insert(path);
        }
        // Sort the overlays for determinism.
        let mut overlays: Vec<(&String, &'a AdminTypeFile)> = live_files
            .iter()
            .filter(|(path, _)| !seen.contains(*path))
            .collect();
        overlays.sort_by(|left, right| left.0.cmp(right.0));
        Ok(AdminTypeFiles {
            stored,
            shadowed,
            overlays: overlays.into_iter().map(|(_, file)| file).collect(),
        })
    }
}

/// One type file borrowed from an overlay or shared from the repository
/// cache.
pub(crate) enum AdminTypeFileRef<'a> {
    Live(&'a AdminTypeFile),
    /// A non-empty repository view; the first value is the file.
    Stored(std::sync::Arc<[AdminTypeFile]>),
}

impl std::ops::Deref for AdminTypeFileRef<'_> {
    type Target = AdminTypeFile;

    fn deref(&self) -> &AdminTypeFile {
        match self {
            Self::Live(file) => file,
            Self::Stored(values) => &values[0],
        }
    }
}

/// The persisted type catalog followed by unshadowed overlays.
pub(crate) struct AdminTypeFiles<'a> {
    stored: std::sync::Arc<[AdminTypeFile]>,
    /// Per stored file: replaced by an overlay. Empty means none.
    shadowed: Vec<bool>,
    overlays: Vec<&'a AdminTypeFile>,
}

impl AdminTypeFiles<'_> {
    pub(crate) fn iter(&self) -> impl Iterator<Item = &AdminTypeFile> {
        self.stored
            .iter()
            .enumerate()
            .filter(|(index, _)| !self.shadowed.get(*index).copied().unwrap_or(false))
            .map(|(_, file)| file)
            .chain(self.overlays.iter().copied())
    }
}

impl<'s> IntoIterator for &'s AdminTypeFiles<'_> {
    type Item = &'s AdminTypeFile;
    type IntoIter = Box<dyn Iterator<Item = &'s AdminTypeFile> + 's>;

    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.iter())
    }
}
