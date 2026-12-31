//! The Administration indexer and its repositories.

use std::sync::{Arc, RwLock};

use swlsp_store::Store;

use crate::*;

const REPO_COMPONENT: u16 = 1 << 0;
const REPO_DEFINITION: u16 = 1 << 1;
const REPO_MIXIN: u16 = 1 << 2;
const REPO_DIRECTIVE: u16 = 1 << 3;
const REPO_FILTER: u16 = 1 << 4;
const REPO_CMS: u16 = 1 << 5;
const REPO_MODULE: u16 = 1 << 6;
const REPO_SERVICE: u16 = 1 << 7;
const REPO_STORE: u16 = 1 << 8;
const REPO_STORE_FACTORY: u16 = 1 << 9;
const REPO_PRIVILEGE: u16 = 1 << 10;
const REPO_USAGE: u16 = 1 << 11;
const REPO_TYPE: u16 = 1 << 12;
const REPO_CMS_CONSTANT: u16 = 1 << 13;
const REPO_OVERRIDE_BLOCK: u16 = 1 << 14;
const REPO_PASSED_PROPS: u16 = 1 << 15;

/// Indexes Administration components, registries, usages and TypeScript
/// types into namespaced repositories of the workspace store.
pub struct AdminComponentIndexer {
    pub(crate) component_index: DataIndexer<VueComponent>,
    pub(crate) definition_index: DataIndexer<ComponentDefinition>,
    pub(crate) mixin_index: DataIndexer<AdminMixin>,
    pub(crate) directive_index: DataIndexer<AdminDirective>,
    pub(crate) filter_index: DataIndexer<AdminFilter>,
    pub(crate) cms_constants: DataIndexer<cms_config::ConfigConstant>,
    pub(crate) cms_index: DataIndexer<AdminCMSRegistration>,
    pub(crate) module_index: DataIndexer<AdminModule>,
    pub(crate) service_index: DataIndexer<AdminService>,
    pub(crate) store_index: DataIndexer<AdminStore>,
    pub(crate) store_factory_index: DataIndexer<AdminStoreFactory>,
    pub(crate) privilege_index: DataIndexer<AdminPrivilege>,
    pub(crate) usage_index: DataIndexer<CompactAdminUsages>,
    pub(crate) type_index: DataIndexer<AdminTypeFile>,
    /// Per template file, keyed by block name.
    pub(crate) override_blocks: DataIndexer<OverrideBlock>,
    /// Per template file, keyed by the component that receives the props.
    pub(crate) passed_props: DataIndexer<VuePassedProps>,
    /// Per-file bitmask of repositories currently holding rows for that path,
    /// so empty writes to untouched repositories skip SQLite on cold indexing.
    indexed_repos: Arc<RwLock<HashMap<u128, u16>>>,
    /// Template path → component name, plus whether the catalog is built.
    pub(crate) template_cache: RwLock<TemplateComponentCache>,
    /// Effective components by name, tagged with the index epoch.
    pub(crate) effective_cache: RwLock<EffectiveComponentCache>,
    /// Open-document overlays. Write through
    /// [`Self::live_mut`], which advances `live_revision`.
    pub(crate) live: RwLock<LiveDocuments>,
    /// Advanced by every change to the open-document overlays.
    pub(crate) live_revision: std::sync::atomic::AtomicU64,
    /// The persisted catalog merged with open legacy documents, keyed by the
    /// persisted view and the legacy-document generation it was built from.
    pub(crate) merged_components: std::sync::Mutex<Option<MergedComponents>>,
    /// Component names by normalized definition path for one catalog view.
    pub(crate) definition_paths: std::sync::Mutex<Option<DefinitionPathIndex>>,
    pub(crate) entity_schema: EntitySchemaSource,
    pub(crate) api_responses: ApiResponseSource,
}

#[derive(Debug)]
pub(crate) struct DefinitionPathIndex {
    pub catalog: std::sync::Arc<[VueComponent]>,
    /// Normalized non-empty `definition_path` → (name, file path).
    pub by_definition: HashMap<String, Vec<(String, String)>>,
    /// Raw `file_path` of components without a definition path → (name,
    /// file path).
    pub by_file: HashMap<String, Vec<(String, String)>>,
}

#[derive(Debug)]
pub(crate) struct MergedComponents {
    pub persisted: std::sync::Arc<[VueComponent]>,
    pub generation: u64,
    pub merged: std::sync::Arc<[VueComponent]>,
}

#[derive(Debug, Default)]
pub(crate) struct TemplateComponentCache {
    pub components: HashMap<String, String>,
    pub catalog_built: bool,
    /// Normalized template paths proven to have no component in the
    /// current generation, so repeated lookups skip the full scan.
    pub misses: HashSet<String>,
}

#[derive(Debug, Default)]
pub(crate) struct EffectiveComponentCache {
    /// By how many levels of parent templates typed the props, then by name.
    pub components: [HashMap<String, std::sync::Arc<VueComponent>>; PASSED_PROP_LEVELS + 1],
    pub route_hosts: Option<std::sync::Arc<HashMap<String, BTreeSet<String>>>>,
    /// The types of services by name; `None` for unknown ones.
    pub services: HashMap<String, Option<ResolvedVueExpressionType>>,
    /// The components as template tags see them.
    pub tags: HashMap<String, std::sync::Arc<VueComponent>>,
    pub epoch: u64,
}

#[derive(Debug, Default)]
pub(crate) struct LiveDocuments {
    pub vue_documents: HashMap<String, ComponentDefinition>,
    pub legacy_documents: HashMap<String, std::sync::Arc<LiveLegacyDocument>>,
    pub runtime_documents: HashMap<String, std::sync::Arc<LiveLegacyDocument>>,
    pub twig_templates: HashMap<String, TemplateParseResult>,
    /// The `<sw-block extends>` blocks of open `.override.vue` files.
    pub native_override_blocks: HashMap<String, Vec<OverrideBlock>>,
    pub type_files: HashMap<String, AdminTypeFile>,
    /// Bumped whenever `legacy_documents` changes.
    pub legacy_generation: u64,
}

impl AdminComponentIndexer {
    /// Write access to the open-document overlays; every write advances the
    /// index revision.
    pub(crate) fn live_mut(&self) -> std::sync::RwLockWriteGuard<'_, LiveDocuments> {
        self.live_revision
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        crate::indexer_components::write_lock(&self.live)
    }

    /// Opens the repositories inside `store`, or isolated databases below
    /// `config_dir` when no store is given.
    pub fn new(config_dir: &str, store: Option<&Store>) -> IndexResult<Self> {
        fn open<T>(
            config_dir: &str,
            store: Option<&Store>,
            file: &str,
            namespace: &str,
        ) -> IndexResult<DataIndexer<T>>
        where
            T: Serialize + serde::de::DeserializeOwned + Send + Sync + 'static,
        {
            DataIndexer::repository(
                std::path::Path::new(config_dir).join(file),
                namespace,
                store,
            )
        }
        let indexer = Self {
            component_index: open(config_dir, store, "admin_component.db", "admin.components")?,
            definition_index: open(
                config_dir,
                store,
                "admin_component_definition.db",
                "admin.definitions",
            )?,
            mixin_index: open(config_dir, store, "admin_mixin.db", "admin.mixins")?,
            directive_index: open(config_dir, store, "admin_directive.db", "admin.directives")?,
            filter_index: open(config_dir, store, "admin_filter.db", "admin.filters")?,
            cms_constants: open(
                config_dir,
                store,
                "admin_cms_constants.db",
                "admin.cms_constants",
            )?,
            cms_index: open(config_dir, store, "admin_cms.db", "admin.cms")?,
            module_index: open(config_dir, store, "admin_module.db", "admin.modules")?,
            service_index: open(config_dir, store, "admin_service.db", "admin.services")?,
            store_index: open(config_dir, store, "admin_store.db", "admin.stores")?,
            store_factory_index: open(
                config_dir,
                store,
                "admin_store_factory.db",
                "admin.store_factories",
            )?,
            privilege_index: open(config_dir, store, "admin_privilege.db", "admin.privileges")?,
            usage_index: open(config_dir, store, "admin_usage.db", "admin.usages")?
                .without_value_compression(),
            type_index: open(config_dir, store, "admin_type.db", "admin.types")?,
            override_blocks: open(
                config_dir,
                store,
                "admin_override_block.db",
                "admin.override_blocks",
            )?,
            passed_props: open(
                config_dir,
                store,
                "admin_passed_props.db",
                "admin.passed_props",
            )?,
            indexed_repos: Arc::default(),
            template_cache: RwLock::default(),
            effective_cache: RwLock::default(),
            live: RwLock::default(),
            live_revision: std::sync::atomic::AtomicU64::new(0),
            merged_components: std::sync::Mutex::default(),
            definition_paths: std::sync::Mutex::default(),
            entity_schema: EntitySchemaSource::default(),
            api_responses: ApiResponseSource::default(),
        };
        let mut repos: HashMap<u128, u16> = HashMap::new();
        fn hydrate<T>(
            repos: &mut HashMap<u128, u16>,
            index: &DataIndexer<T>,
            bit: u16,
        ) -> IndexResult<()>
        where
            T: Serialize + serde::de::DeserializeOwned + Send + Sync + 'static,
        {
            index.visit_all_file_paths_unordered(|path| {
                *repos
                    .entry(swlsp_store::path_fingerprint(path))
                    .or_default() |= bit;
            })
        }
        hydrate(&mut repos, &indexer.component_index, REPO_COMPONENT)?;
        hydrate(&mut repos, &indexer.definition_index, REPO_DEFINITION)?;
        hydrate(&mut repos, &indexer.mixin_index, REPO_MIXIN)?;
        hydrate(&mut repos, &indexer.directive_index, REPO_DIRECTIVE)?;
        hydrate(&mut repos, &indexer.filter_index, REPO_FILTER)?;
        hydrate(&mut repos, &indexer.cms_index, REPO_CMS)?;
        hydrate(&mut repos, &indexer.cms_constants, REPO_CMS_CONSTANT)?;
        hydrate(&mut repos, &indexer.module_index, REPO_MODULE)?;
        hydrate(&mut repos, &indexer.service_index, REPO_SERVICE)?;
        hydrate(&mut repos, &indexer.store_index, REPO_STORE)?;
        hydrate(&mut repos, &indexer.store_factory_index, REPO_STORE_FACTORY)?;
        hydrate(&mut repos, &indexer.privilege_index, REPO_PRIVILEGE)?;
        hydrate(&mut repos, &indexer.usage_index, REPO_USAGE)?;
        hydrate(&mut repos, &indexer.type_index, REPO_TYPE)?;
        hydrate(&mut repos, &indexer.override_blocks, REPO_OVERRIDE_BLOCK)?;
        hydrate(&mut repos, &indexer.passed_props, REPO_PASSED_PROPS)?;
        *crate::indexer_components::write_lock(&indexer.indexed_repos) = repos;
        Ok(indexer)
    }
}

/// Runs every repository operation, even after a failure, and returns the
/// first error.
fn join_errors(results: impl IntoIterator<Item = IndexResult<()>>) -> IndexResult<()> {
    let mut first = Ok(());
    for result in results {
        if first.is_ok() && result.is_err() {
            first = result;
        }
    }
    first
}

/// Reads and parses a template file; `None` when it cannot be read.
pub(crate) fn template_from_file(path: &str) -> Option<TemplateParseResult> {
    parse_template_from_file(path).ok()
}

impl AdminComponentIndexer {
    fn repo_mask(&self, file_path: &str) -> u16 {
        let key = swlsp_store::path_fingerprint(file_path);
        crate::indexer_components::read_lock(&self.indexed_repos)
            .get(&key)
            .copied()
            .unwrap_or(0)
    }

    fn publish_repo_mask(
        &self,
        mutation: Option<&Mutation>,
        update: impl FnOnce(&mut HashMap<u128, u16>) + Send + 'static,
    ) -> IndexResult<()> {
        let repos = self.indexed_repos.clone();
        let publish = move || update(&mut crate::indexer_components::write_lock(&repos));
        match mutation {
            Some(mutation) => mutation.after_commit(publish),
            None => {
                publish();
                Ok(())
            }
        }
    }

    fn save_type_file(
        &self,
        prepared: &mut PreparedAdminFile,
        file_path: &str,
        source: &str,
        line_index: &LineIndex,
    ) {
        let type_file = parse_admin_type_file(file_path, source, Some(line_index));
        self.store_type_file(prepared, &type_file);
    }

    fn store_type_file(&self, prepared: &mut PreparedAdminFile, type_file: &AdminTypeFile) {
        let mut items = Vec::new();
        if (!type_file.declarations.is_empty() || !type_file.imports.is_empty())
            && let Ok(encoded) = self.type_index.encode_for_storage(type_file)
        {
            items.push((type_file.file_path.clone(), encoded));
        }
        prepared.types = Some(items);
    }

    fn save_usages(&self, prepared: &mut PreparedAdminFile, usages: Vec<AdminUsageSet>) {
        if usages.is_empty() {
            prepared.usages = Some(Vec::new());
            return;
        }
        let mut batch: HashMap<String, Vec<AdminSourceRange>> =
            HashMap::with_capacity(usages.len());
        for usage in usages {
            batch.insert(
                admin_usage_key(usage.kind, &usage.owner, &usage.name),
                usage.occurrences,
            );
        }
        let mut encoded = Vec::with_capacity(batch.len());
        for (key, occurrences) in batch {
            let compact = CompactAdminUsages::encode(&occurrences);
            if let Ok(bytes) = self.usage_index.encode_for_storage(&compact) {
                encoded.push((key, bytes));
            }
        }
        encoded.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        prepared.usages = Some(encoded);
    }

    fn encode_map<T>(repo: &DataIndexer<T>, map: BTreeMap<String, T>) -> Vec<(String, Vec<u8>)>
    where
        T: Serialize + serde::de::DeserializeOwned + Send + Sync + 'static,
    {
        if map.is_empty() {
            return Vec::new();
        }
        let mut encoded = Vec::with_capacity(map.len());
        for (key, item) in map {
            if let Ok(bytes) = repo.encode_for_storage(&item) {
                encoded.push((key, bytes));
            }
        }
        encoded
    }

    fn index_file(&self, file: &ParsedFile) -> IndexResult<()> {
        self.prepare_file(file).apply(self, file)
    }

    /// Parses `file` and records every repository update it implies, without
    /// touching the database. The scanner runs this outside the shared write
    /// transaction (in parallel); [`PreparedAdminFile::apply`] replays the
    /// updates and skips empty writes for untouched repositories.
    pub(crate) fn prepare_file(&self, file: &ParsedFile) -> PreparedAdminFile {
        let mut prepared = PreparedAdminFile::default();
        let file_path = file.path();
        if is_meteor_declaration_path(file_path) {
            prepared.invalidate_caches = true;
            self.save_type_file(&mut prepared, file_path, file.source(), file.line_index());
            let mut components = BTreeMap::new();
            if let Some(component) = parse_meteor_declaration(file_path, file.source()) {
                add_admin_component_workspace_symbols(
                    &mut prepared,
                    std::slice::from_ref(&component),
                );
                components.insert(component.name.clone(), component);
            }
            prepared.components = Some(Self::encode_map(&self.component_index, components));
            self.save_usages(&mut prepared, Vec::new());
            return prepared;
        }
        let ext = file.extension();
        if ext == ".twig" && is_administration_source_path(file_path) {
            prepared.invalidate_caches = true;
            let Some(tree) = file.syntax_tree() else {
                self.save_usages(&mut prepared, Vec::new());
                prepared.override_blocks = Some(BTreeMap::new());
                prepared.passed_props = Some(BTreeMap::new());
                return prepared;
            };
            prepared.override_blocks = Some(keyed(
                &parse_override_blocks(&tree.root(), file.line_index()),
                |block| block.name.clone(),
            ));
            let (usages, passed_props) = parse_admin_twig_template(
                &tree.root(),
                file.source(),
                file_path,
                file.line_index(),
            );
            prepared.passed_props = Some(passed_props);
            self.save_usages(&mut prepared, usages);
            return prepared;
        }
        if ext != ".js" && ext != ".ts" && ext != ".vue" {
            return prepared;
        }
        // Generated Vite, Storybook and test bundles repeat registry-looking
        // strings without declaring project symbols.
        if !is_administration_source_path(file_path) {
            return prepared;
        }
        prepared.invalidate_caches = true;
        let Some(tree) = file.syntax_tree() else {
            return prepared;
        };
        let root = tree.root();
        let source = file.source();
        let line_index = file.line_index();
        let mut vue_sections = Vec::new();
        let mut vue_uses_typescript = false;
        if ext == ".vue" {
            vue_sections = swlsp_parser_vue::sections(source);
            vue_uses_typescript = vue_sections.iter().any(|section| {
                section.kind == swlsp_parser_vue::SectionKind::Script
                    && section.language.eq_ignore_ascii_case("ts")
            });
        }
        if ext != ".vue" {
            let type_file = parse_admin_script_types(file_path, &root, source, line_index);
            self.store_type_file(&mut prepared, &type_file);
        } else if vue_uses_typescript {
            let type_source = vue_script_type_source(source, &vue_sections);
            self.save_type_file(&mut prepared, file_path, &type_source, line_index);
        }

        let analysis = JavaScriptDocumentAnalysis::new_with_source(&root, Some(source));
        let exports = analysis.nodes_of_kind(jssyntax::JS_EXPORT_DEFAULT);
        let default_parsed = exports
            .first()
            .map(|export| parse_component_definition_from_export(&root, export, line_index));
        let default_definition = default_parsed.as_ref().map(|(def, _)| def);

        let mut components: BTreeMap<String, VueComponent> = BTreeMap::new();
        let mut definitions: BTreeMap<String, ComponentDefinition> = BTreeMap::new();
        let mut inline_object_ranges: Vec<(TextRange, usize)> = Vec::new();
        let registered = parse_component_registrations_with_objects(
            &root,
            Some(source),
            file_path,
            line_index,
            &analysis,
            Some(&mut inline_object_ranges),
        );

        let mut preparsed_objects: HashMap<TextRange, &ComponentDefinition> = HashMap::new();
        if let Some((definition, Some(range))) = default_parsed.as_ref() {
            preparsed_objects.insert(*range, definition);
        }
        for &(range, component_index) in &inline_object_ranges {
            if let Some(definition) = registered[component_index].inline_definition.as_deref() {
                preparsed_objects.insert(range, definition);
            }
        }

        let mut usages = parse_admin_javascript_usages_with_analysis(
            &root,
            Some(source),
            file_path,
            line_index,
            &analysis,
            default_definition,
            &preparsed_objects,
        );
        if is_vue_override_path(file_path) {
            prepared.override_blocks = Some(keyed(
                &parse_native_override_blocks(&root, file_path, line_index),
                |block| block.name.clone(),
            ));
        }
        if ext == ".vue" {
            usages.extend(parse_admin_twig_usages_with_source(
                &root,
                Some(source),
                file_path,
                line_index,
            ));
        }
        self.save_usages(&mut prepared, usages);

        drop(preparsed_objects);
        let default_definition = default_parsed.map(|(def, _)| def);

        if !registered.is_empty() {
            for component in &registered {
                components.insert(component.name.clone(), component.clone());
                if let Some(definition) = &component.inline_definition {
                    definitions.insert(component.name.clone(), (**definition).clone());
                }
            }
            add_admin_component_workspace_symbols(&mut prepared, &registered);
        }

        let (mixins, modules) =
            parse_mixins_and_modules_with_analysis(&root, file_path, line_index, &analysis);
        prepared.mixins = Some(keyed(&mixins, |mixin| mixin.name.clone()));
        prepared.modules = Some(keyed(&modules, |module| module.name.clone()));
        add_admin_mixins_and_modules_workspace_symbols(&mut prepared, &mixins, &modules);

        let runtime =
            parse_admin_runtime_all_with_analysis(&root, file_path, line_index, &analysis);
        let privileges = parse_admin_privileges_with_analysis(file_path, line_index, &analysis);
        let mut factories = Vec::new();
        if let Some(factory) = runtime.store_factory {
            factories.push((normalize_definition_path(file_path), factory));
        }
        prepared.services = Some(keyed(&runtime.services, |service| service.name.clone()));
        prepared.stores = Some(keyed(&runtime.stores, |store| store.name.clone()));
        prepared.store_factories = Some(factories);
        prepared.directives = Some(keyed(&runtime.directives, |directive| {
            directive.name.clone()
        }));
        prepared.filters = Some(keyed(&runtime.filters, |filter| filter.name.clone()));
        prepared.cms_constants = Some(cms_config::config_constants(&root, source));
        prepared.cms = Some(keyed(&runtime.cms_registrations, |registration| {
            admin_cms_key(registration.kind, &registration.name)
        }));
        prepared.privileges = Some(keyed(&privileges, |privilege| privilege.name.clone()));
        add_admin_runtime_workspace_symbols(
            &mut prepared,
            &runtime.services,
            &runtime.stores,
            &runtime.directives,
            &runtime.filters,
            &runtime.cms_registrations,
            &privileges,
        );

        let handled_by_wrap = Self::extract_wrapped_component(
            &mut prepared,
            &mut components,
            &mut definitions,
            file_path,
            &root,
            line_index,
            exports,
        );
        if !handled_by_wrap {
            if ext == ".vue" {
                if let Some(definition) = parse_vue_definition_with_base(
                    file_path,
                    &root,
                    source,
                    line_index,
                    &vue_sections,
                    default_definition,
                    !exports.is_empty(),
                ) {
                    definitions.clear();
                    definitions.insert(normalize_definition_path(file_path), definition);
                }
            } else if let Some(first) = exports.first()
                && let Some(expression) = jsquery::export_default_expression(first)
                && component_definition_object(&expression).is_some()
                && let Some(mut definition) = default_definition
            {
                set_definition_file_path(&mut definition, file_path);
                if !definition.template_path.is_empty() {
                    let mut template_abs_path = definition.template_path.clone();
                    if !filepath::is_abs(&template_abs_path) {
                        template_abs_path =
                            resolve_template_path(file_path, &definition.template_path);
                        definition.template_path = template_abs_path.clone();
                    }
                    if let Some(result) = template_from_file(&template_abs_path) {
                        definition.slots = result.slots;
                        definition.blocks = result.blocks;
                        definition.attrs_targets = result.attrs_targets;
                        definition.template_refs = result.template_refs;
                    }
                }
                definitions.clear();
                definitions.insert(normalize_definition_path(file_path), definition);
            }
        }

        prepared.components = Some(Self::encode_map(&self.component_index, components));
        prepared.definitions = Some(Self::encode_map(&self.definition_index, definitions));
        prepared
    }

    /// Extracts `export default Shopware.Component.wrapComponentConfig(...)`.
    /// Returns whether the file was such a wrapper.
    fn extract_wrapped_component(
        prepared: &mut PreparedAdminFile,
        components: &mut BTreeMap<String, VueComponent>,
        definitions: &mut BTreeMap<String, ComponentDefinition>,
        file_path: &str,
        root: &SyntaxNode,
        line_index: &LineIndex,
        exports: &[SyntaxNode],
    ) -> bool {
        let mut found = None;
        for candidate in exports {
            let Some(expression) = jsquery::export_default_expression(candidate) else {
                continue;
            };
            if matches!(
                jsquery::call_name(&expression).as_deref(),
                Some("Shopware.Component.wrapComponentConfig" | "Component.wrapComponentConfig")
            ) {
                found = Some((candidate, expression));
                break;
            }
        }
        let Some((export_node, call_expression)) = found else {
            return false;
        };
        let component_name = derive_component_name_from_path(file_path);
        if component_name.is_empty() {
            return true;
        }
        let Some(config_object) = component_definition_object(&call_expression) else {
            return true;
        };
        let mut definition =
            parse_inline_definition(Some(root), &config_object, file_path, line_index);
        if let Some(definition) = definition.as_mut() {
            definition.deprecated = component_deprecation(export_node, Some(&config_object));
            set_definition_file_path(definition, file_path);
            if let Some(template_path) = jsquery::import_path(root, "template")
                && !template_path.is_empty()
            {
                let template_abs_path = resolve_template_path(file_path, &template_path);
                definition.template_path = template_abs_path.clone();
                if let Some(result) = template_from_file(&template_abs_path) {
                    definition.slots = result.slots;
                    definition.blocks = result.blocks;
                    definition.attrs_targets = result.attrs_targets;
                    definition.template_refs = result.template_refs;
                }
            }
        }
        let (line, _) = line_index.position(u32::from(export_node.range_trimmed_trivia().start()));
        let mut component = VueComponent {
            name: component_name.clone(),
            file_path: file_path.to_owned(),
            line: line + 1,
            definition_path: file_path.to_owned(),
            ..Default::default()
        };
        if let Some(definition) = &definition {
            component.deprecated = definition.deprecated.clone();
            component.props = definition.props.clone();
            component.model_prop = definition.model_prop.clone();
            component.model_event = definition.model_event.clone();
            component.emits = definition.emits.clone();
            component.declared_emits = definition.declared_emits.clone();
            component.events = definition.events.clone();
            component.methods = definition.methods.clone();
            component.computed = definition.computed.clone();
            component.data = definition.data.clone();
            component.injected = definition.injected.clone();
            component.mixins = definition.mixins.clone();
            component.local_components = definition.local_components.clone();
            component.local_directives = definition.local_directives.clone();
            component.members = definition.members.clone();
            component.slots = definition.slots.clone();
            component.blocks = definition.blocks.clone();
            component.attrs_targets = definition.attrs_targets.clone();
            component.template_refs = definition.template_refs.clone();
            component.template_path = definition.template_path.clone();
            component.inline_definition = Some(Box::new(definition.clone()));
        }
        add_admin_component_workspace_symbols(prepared, std::slice::from_ref(&component));
        components.clear();
        components.insert(component_name.clone(), component);
        if let Some(definition) = definition {
            definitions.clear();
            definitions.insert(component_name, definition);
        }
        true
    }

    pub(crate) fn removed_files_impl(
        &self,
        paths: &[String],
        mutation: Option<&Mutation>,
    ) -> IndexResult<()> {
        self.invalidate_template_component_cache();
        join_errors([
            self.component_index
                .batch_delete_by_file_paths_in(mutation, paths),
            self.definition_index
                .batch_delete_by_file_paths_in(mutation, paths),
            self.mixin_index
                .batch_delete_by_file_paths_in(mutation, paths),
            self.directive_index
                .batch_delete_by_file_paths_in(mutation, paths),
            self.filter_index
                .batch_delete_by_file_paths_in(mutation, paths),
            self.cms_constants
                .batch_delete_by_file_paths_in(mutation, paths),
            self.cms_index
                .batch_delete_by_file_paths_in(mutation, paths),
            self.module_index
                .batch_delete_by_file_paths_in(mutation, paths),
            self.service_index
                .batch_delete_by_file_paths_in(mutation, paths),
            self.store_index
                .batch_delete_by_file_paths_in(mutation, paths),
            self.store_factory_index
                .batch_delete_by_file_paths_in(mutation, paths),
            self.privilege_index
                .batch_delete_by_file_paths_in(mutation, paths),
            self.usage_index
                .batch_delete_by_file_paths_in(mutation, paths),
            self.type_index
                .batch_delete_by_file_paths_in(mutation, paths),
            self.override_blocks
                .batch_delete_by_file_paths_in(mutation, paths),
            self.passed_props
                .batch_delete_by_file_paths_in(mutation, paths),
        ])?;
        let removed: Vec<u128> = paths
            .iter()
            .map(|path| swlsp_store::path_fingerprint(path))
            .collect();
        self.publish_repo_mask(mutation, move |repos| {
            for key in &removed {
                repos.remove(key);
            }
        })
    }

    pub(crate) fn clear_impl(&self, mutation: Option<&Mutation>) -> IndexResult<()> {
        self.invalidate_template_component_cache();
        join_errors([
            self.component_index.clear_in(mutation),
            self.definition_index.clear_in(mutation),
            self.mixin_index.clear_in(mutation),
            self.directive_index.clear_in(mutation),
            self.filter_index.clear_in(mutation),
            self.cms_constants.clear_in(mutation),
            self.cms_index.clear_in(mutation),
            self.module_index.clear_in(mutation),
            self.service_index.clear_in(mutation),
            self.store_index.clear_in(mutation),
            self.store_factory_index.clear_in(mutation),
            self.privilege_index.clear_in(mutation),
            self.usage_index.clear_in(mutation),
            self.type_index.clear_in(mutation),
            self.override_blocks.clear_in(mutation),
            self.passed_props.clear_in(mutation),
        ])?;
        self.publish_repo_mask(mutation, HashMap::clear)
    }

    fn close_all(&self) -> IndexResult<()> {
        join_errors([
            self.component_index.close(),
            self.definition_index.close(),
            self.mixin_index.close(),
            self.directive_index.close(),
            self.filter_index.close(),
            self.cms_constants.close(),
            self.cms_index.close(),
            self.module_index.close(),
            self.service_index.close(),
            self.store_index.close(),
            self.store_factory_index.close(),
            self.privilege_index.close(),
            self.usage_index.close(),
            self.type_index.close(),
            self.override_blocks.close(),
            self.passed_props.close(),
        ])
    }
}

/// Builds `key -> value` items where later values with the same key win.
/// Rows are saved, and later listed, in the order of this map.
fn keyed<T: Clone>(values: &[T], key: impl Fn(&T) -> String) -> BTreeMap<String, T> {
    values
        .iter()
        .map(|value| (key(value), value.clone()))
        .collect()
}

/// Parses a Vue SFC's Options API and `<script setup>` definition plus its
/// template contracts. `None` when the file has neither a definition nor a
/// template (shared by indexing and the live-document overlay).
pub(crate) fn parse_vue_definition(
    file_path: &str,
    root: &SyntaxNode,
    source: &str,
    line_index: &LineIndex,
    sections: &[swlsp_parser_vue::Section],
) -> Option<ComponentDefinition> {
    let has_export_default = !jsquery::export_defaults(root).is_empty();
    let base =
        has_export_default.then(|| parse_component_definition_with_line_index(root, line_index));
    parse_vue_definition_with_base(
        file_path,
        root,
        source,
        line_index,
        sections,
        base,
        has_export_default,
    )
}

fn parse_vue_definition_with_base(
    file_path: &str,
    root: &SyntaxNode,
    source: &str,
    line_index: &LineIndex,
    sections: &[swlsp_parser_vue::Section],
    base: Option<ComponentDefinition>,
    mut has_definition: bool,
) -> Option<ComponentDefinition> {
    let mut definition = base.unwrap_or_default();
    let mut has_template = false;
    for section in sections {
        match section.kind {
            swlsp_parser_vue::SectionKind::Template => has_template = true,
            swlsp_parser_vue::SectionKind::Script => {
                if !section.setup {
                    continue;
                }
                if let Some(setup) = parse_script_setup_definition(
                    root,
                    source,
                    file_path,
                    line_index,
                    section.body_range,
                ) {
                    definition = merge_component_definitions(definition, &setup);
                    has_definition = true;
                }
            }
            _ => {}
        }
    }
    if !has_definition && !has_template {
        return None;
    }
    if has_template {
        definition.has_template = true;
        definition.template_path = file_path.to_owned();
        let mut template = parse_template_tree(root, source, line_index);
        set_template_source_paths(&mut template, file_path);
        definition.slots = template.slots;
        definition.blocks = template.blocks;
        definition.attrs_targets = template.attrs_targets;
        definition.template_refs = template.template_refs;
        if !is_vue_override_path(file_path) {
            let mut native = TemplateParseResult {
                blocks: parse_native_blocks(root, line_index),
                ..Default::default()
            };
            set_template_source_paths(&mut native, file_path);
            definition.blocks.extend(native.blocks);
        }
    }
    set_definition_file_path(&mut definition, file_path);
    Some(definition)
}

impl swlsp_store::Indexer for AdminComponentIndexer {
    fn id(&self) -> &str {
        "admin.component.indexer"
    }

    fn index(&self, file: &ParsedFile) -> IndexResult<()> {
        self.index_file(file)
    }

    fn removed_files(&self, paths: &[String]) -> IndexResult<()> {
        self.removed_files_impl(paths, None)
    }

    fn close(&self) -> IndexResult<()> {
        self.close_all()
    }

    fn clear(&self) -> IndexResult<()> {
        self.clear_impl(None)
    }

    fn as_preparing(&self) -> Option<&dyn swlsp_store::PreparingIndexer> {
        Some(self)
    }

    fn as_supplemental_path(&self) -> Option<&dyn swlsp_store::SupplementalPathIndexer> {
        Some(self)
    }

    fn as_supplemental_syntax(&self) -> Option<&dyn swlsp_store::SupplementalSyntaxIndexer> {
        Some(self)
    }

    fn as_transactional_remover(&self) -> Option<&dyn swlsp_store::TransactionalRemover> {
        Some(self)
    }

    fn as_transactional_clearer(&self) -> Option<&dyn swlsp_store::TransactionalClearer> {
        Some(self)
    }
}

impl swlsp_store::PreparingIndexer for AdminComponentIndexer {
    fn prepare(&self, file: &ParsedFile) -> IndexResult<Option<swlsp_store::Prepared>> {
        let prepared = self.prepare_file(file);
        if prepared.is_empty() {
            return Ok(None);
        }
        Ok(Some(Box::new(prepared)))
    }

    fn index_prepared(
        &self,
        file: &ParsedFile,
        prepared: Option<&swlsp_store::Prepared>,
    ) -> IndexResult<()> {
        let Some(prepared) = prepared.and_then(|value| value.downcast_ref::<PreparedAdminFile>())
        else {
            return Ok(());
        };
        prepared.apply(self, file)
    }
}

/// Prepared repository updates and workspace symbols extracted from one file,
/// replayed at most once per repository by [`PreparedAdminFile::apply`].
#[derive(Default)]
pub(crate) struct PreparedAdminFile {
    invalidate_caches: bool,
    symbols: Vec<swlsp_store::WorkspaceSymbol>,
    components: Option<Vec<(String, Vec<u8>)>>,
    definitions: Option<Vec<(String, Vec<u8>)>>,
    mixins: Option<BTreeMap<String, AdminMixin>>,
    directives: Option<BTreeMap<String, AdminDirective>>,
    filters: Option<BTreeMap<String, AdminFilter>>,
    cms: Option<BTreeMap<String, AdminCMSRegistration>>,
    cms_constants: Option<BTreeMap<String, cms_config::ConfigConstant>>,
    modules: Option<BTreeMap<String, AdminModule>>,
    services: Option<BTreeMap<String, AdminService>>,
    stores: Option<BTreeMap<String, AdminStore>>,
    store_factories: Option<Vec<(String, AdminStoreFactory)>>,
    privileges: Option<BTreeMap<String, AdminPrivilege>>,
    usages: Option<Vec<(String, Vec<u8>)>>,
    types: Option<Vec<(String, Vec<u8>)>>,
    override_blocks: Option<BTreeMap<String, OverrideBlock>>,
    passed_props: Option<BTreeMap<String, VuePassedProps>>,
}

impl PreparedAdminFile {
    fn is_empty(&self) -> bool {
        !self.invalidate_caches
            && self.symbols.is_empty()
            && self.components.is_none()
            && self.definitions.is_none()
            && self.mixins.is_none()
            && self.directives.is_none()
            && self.filters.is_none()
            && self.cms.is_none()
            && self.cms_constants.is_none()
            && self.modules.is_none()
            && self.services.is_none()
            && self.stores.is_none()
            && self.store_factories.is_none()
            && self.privileges.is_none()
            && self.usages.is_none()
            && self.types.is_none()
            && self.override_blocks.is_none()
            && self.passed_props.is_none()
    }

    /// Records workspace symbols published when this file is persisted.
    pub(crate) fn add_workspace_symbols(&mut self, symbols: Vec<swlsp_store::WorkspaceSymbol>) {
        self.symbols.extend(symbols);
    }

    fn apply(&self, indexer: &AdminComponentIndexer, file: &ParsedFile) -> IndexResult<()> {
        if self.invalidate_caches {
            indexer.invalidate_template_component_cache();
        }
        let path = file.path();
        let mutation = file.mutation();
        let prev_mask = indexer.repo_mask(path);
        let mut next_mask = prev_mask;

        fn save_map<T>(
            repo: &DataIndexer<T>,
            mutation: Option<&Mutation>,
            path: &str,
            items: Option<&BTreeMap<String, T>>,
            bit: u16,
            prev_mask: u16,
            next_mask: &mut u16,
        ) -> IndexResult<()>
        where
            T: Serialize + serde::de::DeserializeOwned + Send + Sync + 'static,
        {
            let Some(items) = items else {
                return Ok(());
            };
            if !items.is_empty() {
                repo.batch_save_items_in(mutation, [(path, items)])?;
                *next_mask |= bit;
            } else if prev_mask & bit != 0 {
                repo.batch_save_items_in(mutation, [(path, items)])?;
                *next_mask &= !bit;
            }
            Ok(())
        }

        fn save_pairs<T>(
            repo: &DataIndexer<T>,
            mutation: Option<&Mutation>,
            path: &str,
            items: Option<&[(String, T)]>,
            bit: u16,
            prev_mask: u16,
            next_mask: &mut u16,
        ) -> IndexResult<()>
        where
            T: Serialize + serde::de::DeserializeOwned + Send + Sync + 'static,
        {
            let Some(items) = items else {
                return Ok(());
            };
            if !items.is_empty() {
                repo.batch_save_items_in(
                    mutation,
                    [(path, items.iter().map(|(key, item)| (key.as_str(), item)))],
                )?;
                *next_mask |= bit;
            } else if prev_mask & bit != 0 {
                repo.batch_save_items_in(mutation, [(path, std::iter::empty::<(&str, &T)>())])?;
                *next_mask &= !bit;
            }
            Ok(())
        }

        fn save_encoded<T>(
            repo: &DataIndexer<T>,
            mutation: Option<&Mutation>,
            path: &str,
            items: Option<&[(String, Vec<u8>)]>,
            bit: u16,
            prev_mask: u16,
            next_mask: &mut u16,
        ) -> IndexResult<()>
        where
            T: Serialize + serde::de::DeserializeOwned + Send + Sync + 'static,
        {
            let Some(items) = items else {
                return Ok(());
            };
            if !items.is_empty() {
                repo.batch_save_encoded_items_in(
                    mutation,
                    [(
                        path,
                        items
                            .iter()
                            .map(|(key, data)| (key.as_str(), data.as_slice())),
                    )],
                )?;
                *next_mask |= bit;
            } else if prev_mask & bit != 0 {
                repo.batch_save_encoded_items_in(
                    mutation,
                    [(path, std::iter::empty::<(&str, &[u8])>())],
                )?;
                *next_mask &= !bit;
            }
            Ok(())
        }

        save_map(
            &indexer.override_blocks,
            mutation,
            path,
            self.override_blocks.as_ref(),
            REPO_OVERRIDE_BLOCK,
            prev_mask,
            &mut next_mask,
        )?;
        save_map(
            &indexer.passed_props,
            mutation,
            path,
            self.passed_props.as_ref(),
            REPO_PASSED_PROPS,
            prev_mask,
            &mut next_mask,
        )?;
        save_encoded(
            &indexer.type_index,
            mutation,
            path,
            self.types.as_deref(),
            REPO_TYPE,
            prev_mask,
            &mut next_mask,
        )?;
        save_encoded(
            &indexer.usage_index,
            mutation,
            path,
            self.usages.as_deref(),
            REPO_USAGE,
            prev_mask,
            &mut next_mask,
        )?;
        save_encoded(
            &indexer.component_index,
            mutation,
            path,
            self.components.as_deref(),
            REPO_COMPONENT,
            prev_mask,
            &mut next_mask,
        )?;
        save_encoded(
            &indexer.definition_index,
            mutation,
            path,
            self.definitions.as_deref(),
            REPO_DEFINITION,
            prev_mask,
            &mut next_mask,
        )?;
        save_map(
            &indexer.mixin_index,
            mutation,
            path,
            self.mixins.as_ref(),
            REPO_MIXIN,
            prev_mask,
            &mut next_mask,
        )?;
        save_map(
            &indexer.module_index,
            mutation,
            path,
            self.modules.as_ref(),
            REPO_MODULE,
            prev_mask,
            &mut next_mask,
        )?;
        save_map(
            &indexer.service_index,
            mutation,
            path,
            self.services.as_ref(),
            REPO_SERVICE,
            prev_mask,
            &mut next_mask,
        )?;
        save_map(
            &indexer.store_index,
            mutation,
            path,
            self.stores.as_ref(),
            REPO_STORE,
            prev_mask,
            &mut next_mask,
        )?;
        save_pairs(
            &indexer.store_factory_index,
            mutation,
            path,
            self.store_factories.as_deref(),
            REPO_STORE_FACTORY,
            prev_mask,
            &mut next_mask,
        )?;
        save_map(
            &indexer.directive_index,
            mutation,
            path,
            self.directives.as_ref(),
            REPO_DIRECTIVE,
            prev_mask,
            &mut next_mask,
        )?;
        save_map(
            &indexer.filter_index,
            mutation,
            path,
            self.filters.as_ref(),
            REPO_FILTER,
            prev_mask,
            &mut next_mask,
        )?;
        save_map(
            &indexer.cms_constants,
            mutation,
            path,
            self.cms_constants.as_ref(),
            REPO_CMS_CONSTANT,
            prev_mask,
            &mut next_mask,
        )?;
        save_map(
            &indexer.cms_index,
            mutation,
            path,
            self.cms.as_ref(),
            REPO_CMS,
            prev_mask,
            &mut next_mask,
        )?;
        save_map(
            &indexer.privilege_index,
            mutation,
            path,
            self.privileges.as_ref(),
            REPO_PRIVILEGE,
            prev_mask,
            &mut next_mask,
        )?;

        if !self.symbols.is_empty() {
            file.add_workspace_symbols(self.symbols.iter().cloned());
        }
        if next_mask != prev_mask {
            let key = swlsp_store::path_fingerprint(path);
            indexer.publish_repo_mask(mutation, move |repos| {
                if next_mask == 0 {
                    repos.remove(&key);
                } else {
                    repos.insert(key, next_mask);
                }
            })?;
        }
        Ok(())
    }
}

impl swlsp_store::SupplementalPathIndexer for AdminComponentIndexer {
    fn should_enter_directory(&self, directory: &str) -> bool {
        let Some(relative) = meteor_package_relative_path(directory) else {
            return false;
        };
        let relative = filepath::to_slash(&relative);
        relative.is_empty()
            || relative == "@shopware-ag"
            || matches!(
                relative.strip_prefix(METEOR_PACKAGE_PATH),
                Some("" | "/dist" | "/dist/esm")
            )
    }

    fn should_index_path(&self, file_path: &str) -> bool {
        is_meteor_declaration_path(file_path)
    }
}

impl swlsp_store::SupplementalSyntaxIndexer for AdminComponentIndexer {
    fn should_preparse_path(&self, _path: &str) -> bool {
        false
    }
}

impl swlsp_store::TransactionalRemover for AdminComponentIndexer {
    fn removed_files_in(&self, paths: &[String], mutation: &Mutation) -> IndexResult<()> {
        self.removed_files_impl(paths, Some(mutation))
    }
}

impl swlsp_store::TransactionalClearer for AdminComponentIndexer {
    fn clear_in(&self, mutation: &Mutation) -> IndexResult<()> {
        self.clear_impl(Some(mutation))
    }
}

/// Keeps only `<script>` bodies of a Vue SFC at their original offsets; every
/// other byte except line breaks becomes a space.
pub(crate) fn vue_script_type_source(
    source: &str,
    sections: &[swlsp_parser_vue::Section],
) -> String {
    let bytes = source.as_bytes();
    let mut masked: Vec<u8> = bytes
        .iter()
        .map(|&byte| {
            if byte == b'\n' || byte == b'\r' {
                byte
            } else {
                b' '
            }
        })
        .collect();
    for section in sections {
        let start = usize::from(section.body_range.start());
        let end = usize::from(section.body_range.end());
        if section.kind != swlsp_parser_vue::SectionKind::Script || end > bytes.len() {
            continue;
        }
        masked[start..end].copy_from_slice(&bytes[start..end]);
    }
    match String::from_utf8(masked) {
        Ok(text) => text,
        Err(error) => String::from_utf8_lossy(error.as_bytes()).into_owned(),
    }
}

pub(crate) fn is_administration_source_path(file_path: &str) -> bool {
    let mut normalized = filepath::to_slash(&filepath::clean(file_path));
    if !normalized.starts_with('/') {
        normalized.insert(0, '/');
    }
    normalized.contains("/Resources/app/administration/src/")
}

pub(crate) fn meteor_package_relative_path(file_path: &str) -> Option<String> {
    if !file_path.contains("node_modules") {
        return None;
    }
    let normalized = filepath::to_slash(&filepath::clean(file_path));
    const MARKER: &str = "/Resources/app/administration/node_modules/";
    match normalized.find(MARKER) {
        Some(position) => Some(
            normalized[position + MARKER.len()..]
                .trim_start_matches('/')
                .to_owned(),
        ),
        None => normalized
            .ends_with(MARKER.trim_end_matches('/'))
            .then(String::new),
    }
}

pub(crate) fn is_meteor_declaration_path(file_path: &str) -> bool {
    if !file_path.ends_with(".d.ts") || !file_path.contains("node_modules") {
        return false;
    }
    let Some(relative) = meteor_package_relative_path(file_path) else {
        return false;
    };
    let normalized = filepath::to_slash(&relative);
    if !normalized
        .strip_prefix(METEOR_PACKAGE_PATH)
        .is_some_and(|rest| rest.starts_with("/dist/esm/"))
    {
        return false;
    }
    let base = filepath::base(&normalized);
    base.starts_with("Mt") && base.ends_with(".d.ts")
}

/// `/path/mt-card/index.ts` -> `mt-card`; `/path/sw-button.js` -> `sw-button`.
pub(crate) fn derive_component_name_from_path(file_path: &str) -> String {
    let base = filepath::base(file_path);
    if base.ends_with(".vue") {
        return vue_component_name(file_path);
    }
    if base == "index.js" || base == "index.ts" {
        return filepath::base(&filepath::dir(file_path));
    }
    let ext = filepath::ext(&base);
    base.strip_suffix(ext).unwrap_or(&base).to_owned()
}

pub(crate) fn merge_component_definitions(
    mut base: ComponentDefinition,
    overlay: &ComponentDefinition,
) -> ComponentDefinition {
    base.props = overlay_script_setup_props(&base.props, &overlay.props);
    base.members = overlay_script_setup_members(&base.members, &overlay.members);
    append_unique_values(&mut base.methods, &overlay.methods);
    append_unique_values(&mut base.computed, &overlay.computed);
    append_unique_values(&mut base.data, &overlay.data);
    append_unique_values(&mut base.injected, &overlay.injected);
    append_unique_values(&mut base.mixins, &overlay.mixins);
    append_unique_values(&mut base.emits, &overlay.emits);
    append_unique_values(&mut base.declared_emits, &overlay.declared_emits);
    for event in &overlay.events {
        append_component_event(&mut base.events, event.clone());
    }
    append_unique_values(
        &mut base.script_setup_prop_types,
        &overlay.script_setup_prop_types,
    );
    append_unique_values(
        &mut base.script_setup_event_types,
        &overlay.script_setup_event_types,
    );
    append_unique_values(
        &mut base.script_setup_slot_types,
        &overlay.script_setup_slot_types,
    );
    base.script_setup_prop_defaults = overlay_script_setup_prop_defaults(
        &base.script_setup_prop_defaults,
        &overlay.script_setup_prop_defaults,
    );
    base.script_setup_prop_bindings = overlay_script_setup_prop_bindings(
        &base.script_setup_prop_bindings,
        &overlay.script_setup_prop_bindings,
    );
    base.local_components =
        overlay_local_components(&base.local_components, &overlay.local_components);
    base.local_directives =
        overlay_local_directives(&base.local_directives, &overlay.local_directives);
    base.assignments.extend(overlay.assignments.iter().cloned());
    base.open_runtime_members = base.open_runtime_members || overlay.open_runtime_members;
    base.open_callables = base.open_callables || overlay.open_callables;
    if !overlay.model_prop.is_empty() || !overlay.model_event.is_empty() {
        base.model_prop = overlay.model_prop.clone();
        base.model_event = overlay.model_event.clone();
    }
    if !overlay.deprecated.is_empty() {
        base.deprecated = overlay.deprecated.clone();
    }
    base
}

/// Appends non-empty values not yet present.
pub(crate) fn append_unique_values(values: &mut Vec<String>, additions: &[String]) {
    for value in additions {
        if value.is_empty() || values.contains(value) {
            continue;
        }
        values.push(value.clone());
    }
}

/// A normalized key for a definition file: no extension, no `/index`.
pub(crate) fn normalize_definition_path(file_path: &str) -> String {
    let ext = filepath::ext(file_path);
    let normalized = file_path.strip_suffix(ext).unwrap_or(file_path);
    normalized
        .strip_suffix("/index")
        .unwrap_or(normalized)
        .to_owned()
}

/// Advanced by every committed change to the Administration repositories and
/// the entity definitions, and by every change to the open-document overlays.
impl swlsp_store::Revisioned for AdminComponentIndexer {
    fn revision(&self) -> u64 {
        [
            self.component_index.revision(),
            self.definition_index.revision(),
            self.mixin_index.revision(),
            self.directive_index.revision(),
            self.filter_index.revision(),
            self.cms_constants.revision(),
            self.cms_index.revision(),
            self.module_index.revision(),
            self.service_index.revision(),
            self.store_index.revision(),
            self.store_factory_index.revision(),
            self.privilege_index.revision(),
            self.usage_index.revision(),
            self.type_index.revision(),
            self.override_blocks.revision(),
            self.passed_props.revision(),
        ]
        .iter()
        .sum::<u64>()
            + self.entity_schema_revision()
            + self.api_responses_revision()
            + self
                .live_revision
                .load(std::sync::atomic::Ordering::Acquire)
    }
}
