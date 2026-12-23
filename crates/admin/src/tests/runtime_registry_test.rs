#![allow(unused_imports)]
use super::support::*;
use crate::*;

fn admin_src(root: &std::path::Path) -> std::path::PathBuf {
    root.join("src/Administration/Resources/app/administration/src")
}

#[test]
fn parse_admin_runtime_registries_test() {
    let source = "
Application.addServiceProvider('feature', factory)
    .addServiceProvider('acl', factory);
Shopware.Service().register('repositoryFactory', factory);

Shopware.Store.register('profile', {
    state() {
        return { currentUser: null, isLoading: false };
    },
    getters: {
        displayName() { return this.currentUser?.name; },
    },
    actions: {
        load() {},
    },
});
Shopware.Store.register({
    id: 'seoUrl',
    state: () => ({ currentSeoUrl: null }),
});";
    let file_path = "/project/src/Administration/Resources/app/administration/src/main.ts";
    let root = parse_js(source);
    let (services, stores) =
        parse_admin_runtime_registries(&root, file_path, &LineIndex::new(source));

    assert_eq!(services.len(), 3);
    let by_name: HashMap<String, AdminService> =
        services.into_iter().map(|s| (s.name.clone(), s)).collect();
    assert_eq!(
        by_name["feature"].kind,
        AdminServiceRegistrationKind::Provider
    );
    assert_eq!(by_name["feature"].line, 2);
    assert_eq!(by_name["acl"].line, 3);
    assert_eq!(
        by_name["repositoryFactory"].kind,
        AdminServiceRegistrationKind::Factory
    );

    assert_eq!(stores.len(), 2);
    let stores: HashMap<String, AdminStore> =
        stores.into_iter().map(|s| (s.name.clone(), s)).collect();
    assert_eq!(stores["profile"].line, 6);
    assert_eq!(stores["seoUrl"].line, 18);
    let kinds: HashMap<&str, AdminStoreMemberKind> = stores["profile"]
        .members
        .iter()
        .map(|m| (m.name.as_str(), m.kind))
        .collect();
    let types: HashMap<&str, &str> = stores["profile"]
        .members
        .iter()
        .map(|m| (m.name.as_str(), m.type_.as_str()))
        .collect();
    assert_eq!(kinds["currentUser"], AdminStoreMemberKind::State);
    assert_eq!(kinds["isLoading"], AdminStoreMemberKind::State);
    assert_eq!(kinds["displayName"], AdminStoreMemberKind::Getter);
    assert_eq!(kinds["load"], AdminStoreMemberKind::Action);
    assert_eq!(types["currentUser"], "null");
    assert_eq!(types["isLoading"], "boolean");
    assert_eq!(types["load"], "() => unknown");
    let member = stores["seoUrl"]
        .member("currentSeoUrl")
        .expect("currentSeoUrl");
    assert_eq!(member.kind, AdminStoreMemberKind::State);
}

#[test]
fn admin_directive_registry_index() {
    let root = temp_dir();
    let idx = new_indexer(&root.path().join("cache"));
    let file_path = path_string(
        &admin_src(root.path()),
        "app/directive/tooltip.directive.ts",
    );
    index_source(
        &idx,
        &file_path,
        "
const { Directive } = Shopware;
Directive.register('tooltip', { mounted() {} });
Shopware.Directive.register('autofocus', { mounted() {} });",
    );

    let directives = idx.get_all_directives().unwrap();
    assert_eq!(directives.len(), 2);
    let by_name: HashMap<String, AdminDirective> = directives
        .into_iter()
        .map(|d| (d.name.clone(), d))
        .collect();
    assert_eq!(by_name["tooltip"].line, 3);
    assert_eq!(by_name["autofocus"].file_path, file_path);

    index_source(&idx, &file_path, "Directive.register('popover', {});");
    let directives = idx.get_all_directives().unwrap();
    assert_eq!(directives.len(), 1);
    assert_eq!(directives[0].name, "popover");
}

#[test]
fn admin_filter_registry_index_and_live_overlay() {
    let root = temp_dir();
    let idx = new_indexer(&root.path().join("cache"));
    let file_path = path_string(&admin_src(root.path()), "app/filter/currency.filter.ts");
    let persisted = "
const { Filter } = Shopware;
Filter.register('currency', (value: number, currency: string): string => String(value));
Shopware.Filter.register('asset', (path: string) => path);";
    index_source(&idx, &file_path, persisted);

    let filters = idx.get_all_filters().unwrap();
    assert_eq!(filters.len(), 2);
    let by_name: HashMap<String, AdminFilter> =
        filters.into_iter().map(|f| (f.name.clone(), f)).collect();
    assert_eq!(by_name["currency"].line, 3);
    assert_eq!(
        by_name["currency"].signature,
        "(value: number, currency: string) => string"
    );
    assert_eq!(by_name["asset"].file_path, file_path);

    let live = "Shopware.Filter.register('date', (value: Date): string => value.toISOString());";
    let live_root = parse_js(live);
    idx.update_live_document(
        &file_path,
        Some(&live_root),
        live,
        Some(&LineIndex::new(live)),
    );
    let filters = idx.get_all_filters().unwrap();
    assert_eq!(filters.len(), 1);
    assert_eq!(filters[0].name, "date");
    assert!(idx.get_filter("currency").unwrap().is_empty());

    idx.remove_live_document(&file_path);
    assert_eq!(idx.get_all_filters().unwrap().len(), 2);
}

#[test]
fn parse_admin_cms_registrations_test() {
    let source = "
Shopware.Service('cmsService').registerCmsElement({
    name: 'hero',
    label: 'cms.hero.label',
    component: 'sw-cms-el-hero',
    configComponent: 'sw-cms-el-config-hero',
    previewComponent: 'sw-cms-el-preview-hero',
});
cmsService.registerCmsBlock({
    name: 'hero-grid',
    category: 'image',
    component: 'sw-cms-block-hero-grid',
    previewComponent: 'sw-cms-preview-hero-grid',
    slots: {
        left: { type: 'hero', default: { config: {} } },
        right: { type: 'image' },
    },
});";
    let registrations = parse_admin_cms_registrations(
        &parse_js(source),
        "/project/Resources/app/administration/src/cms.ts",
        &LineIndex::new(source),
    );
    assert_eq!(registrations.len(), 2);
    let element = &registrations[0];
    assert_eq!(element.kind, AdminCMSRegistrationKind::Element);
    assert_eq!(element.name, "hero");
    assert_eq!(element.label, "cms.hero.label");
    assert_eq!(element.component, "sw-cms-el-hero");
    assert_eq!(element.config_component, "sw-cms-el-config-hero");
    assert_eq!(element.preview_component, "sw-cms-el-preview-hero");
    assert_eq!(element.line, 3);
    assert!(element.name_range.start_character < element.name_range.end_character);

    let block = &registrations[1];
    assert_eq!(block.kind, AdminCMSRegistrationKind::Block);
    assert_eq!(block.name, "hero-grid");
    assert_eq!(block.category, "image");
    assert_eq!(block.slots.len(), 2);
    assert_eq!(block.slots[0].name, "hero");
    assert_eq!(block.slots[1].name, "image");
}

#[test]
fn admin_cms_registry_index() {
    let root = temp_dir();
    let idx = new_indexer(&root.path().join("cache"));
    let file_path = path_string(&admin_src(root.path()), "cms.ts");
    index_source(
        &idx,
        &file_path,
        "
Shopware.Service('cmsService').registerCmsElement({
    name: 'hero', component: 'sw-cms-el-hero',
});
Shopware.Service('cmsService').registerCmsBlock({
    name: 'hero-grid', slots: { content: { type: 'hero' } },
});",
    );
    let elements = idx
        .get_all_cms_registrations_by_kind(AdminCMSRegistrationKind::Element)
        .unwrap();
    assert_eq!(elements.len(), 1);
    assert_eq!(elements[0].name, "hero");
    let blocks = idx
        .get_cms_registration(AdminCMSRegistrationKind::Block, "hero-grid")
        .unwrap();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].slots[0].name, "hero");

    index_source(
        &idx,
        &file_path,
        "const NAME = 'image';\nShopware.Service('cmsService').registerCmsElement({ name: NAME });",
    );
    let elements = idx
        .get_all_cms_registrations_by_kind(AdminCMSRegistrationKind::Element)
        .unwrap();
    assert_eq!(elements.len(), 1);
    assert_eq!(elements[0].name, "image");
    assert!(
        idx.get_all_cms_registrations_by_kind(AdminCMSRegistrationKind::Block)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn admin_runtime_registry_index_prefers_production_definitions() {
    let root = temp_dir();
    let idx = new_indexer(root.path());
    let admin_root = admin_src(root.path());
    let production_path = path_string(&admin_root, "main.ts");
    let test_path = path_string(&admin_root, "main.spec.ts");
    index_source(
        &idx,
        &production_path,
        "
Shopware.Application.addServiceProvider('acl', factory);
Shopware.Store.register('session', { actions: { login() {} } });
",
    );
    index_source(
        &idx,
        &test_path,
        "
Shopware.Service().register('acl', mock);
Shopware.Store.register('session', { actions: { resetMock() {} } });
",
    );

    let services = idx.get_service("acl").unwrap();
    assert_eq!(services.len(), 1);
    assert_eq!(services[0].file_path, production_path);

    let stores = idx.get_store("session").unwrap();
    assert_eq!(stores.len(), 1);
    assert_eq!(stores[0].file_path, production_path);
    assert!(stores[0].member("login").is_some());
    assert!(stores[0].member("resetMock").is_none());
}

#[test]
fn parse_admin_setup_store_factory() {
    let source = "
interface ContextState { app: object; api: object; }
const currentUser = ref<User | null>(null);
const userPending = computed(() => !currentUser.value);
function login() {}
const logout = () => {};
const state: ContextState = reactive({ app: {}, api: {} });

export default function useSession() {
    return {
        ...state,
        currentUser,
        userPending,
        login,
        logout,
    };
}";
    let factory = parse_admin_store_factory(
        &parse_js(source),
        "/project/Resources/app/administration/src/use-session.ts",
        &LineIndex::new(source),
    );
    let bindings = setup_bindings(&parse_js(source), &LineIndex::new(source));
    let state_binding = bindings.get("state").expect("state binding");
    assert!(state_binding.object.is_some());
    let factory = factory.expect("factory");
    let members: HashMap<String, AdminStoreMember> = factory
        .members
        .into_iter()
        .map(|m| (m.name.clone(), m))
        .collect();
    for name in [
        "app",
        "api",
        "currentUser",
        "userPending",
        "login",
        "logout",
    ] {
        assert!(members.contains_key(name), "{name}");
    }
    assert!(!members.contains_key("state"));
    assert_eq!(members["currentUser"].kind, AdminStoreMemberKind::State);
    assert_eq!(members["userPending"].kind, AdminStoreMemberKind::Getter);
    assert_eq!(members["login"].kind, AdminStoreMemberKind::Action);
    assert_eq!(members["logout"].kind, AdminStoreMemberKind::Action);
    assert_eq!(members["currentUser"].line, 3);
    assert_eq!(members["login"].line, 5);
    assert_eq!(members["currentUser"].type_, "User | null");
    assert_eq!(members["login"].type_, "() => unknown");
}

#[test]
fn admin_imported_setup_store_resolves_independently() {
    let root = temp_dir();
    let idx = new_indexer(&root.path().join("cache"));
    let admin_root = admin_src(root.path());
    let store_path = path_string(&admin_root, "app/store/session.store.ts");
    let factory_path = path_string(&admin_root, "app/composables/use-session.ts");
    std::fs::create_dir_all(filepath::dir(&store_path)).unwrap();
    write_file(std::path::Path::new(&factory_path), "");

    let store_source = "
import useSession from '../composables/use-session';
export default Shopware.Store.register('session', useSession);";
    let factory_source = "
const currentUser = ref(null);
function setCurrentUser() {}
export default function useSession() {
    return { currentUser, setCurrentUser };
}";
    index_source(&idx, &store_path, store_source);
    index_source(&idx, &factory_path, factory_source);

    let stores = idx.get_store("session").unwrap();
    assert_eq!(stores.len(), 1);
    assert_eq!(stores[0].factory_name, "useSession");
    assert_eq!(stores[0].factory_path, factory_path);
    let current_user = stores[0].member("currentUser").expect("currentUser");
    assert_eq!(current_user.file_path, factory_path);
    let set_current_user = stores[0].member("setCurrentUser").expect("setCurrentUser");
    assert_eq!(set_current_user.kind, AdminStoreMemberKind::Action);

    let updated_factory = "
const languageId = ref('');
export default function useSession() {
    return { languageId };
}";
    index_source(&idx, &factory_path, updated_factory);
    let stores = idx.get_store("session").unwrap();
    assert_eq!(stores.len(), 1);
    assert!(stores[0].member("currentUser").is_none());
    assert!(stores[0].member("languageId").is_some());
}

#[test]
fn admin_service_resolves_imported_implementation() {
    let root = temp_dir();
    let idx = new_indexer(&root.path().join("cache"));
    let admin_root = admin_src(root.path());
    let registration_path = path_string(&admin_root, "app/main.ts");
    let implementation_path = path_string(&admin_root, "app/service/acl.service.ts");
    write_file(std::path::Path::new(&implementation_path), "");
    let source = "
import AclService from './service/acl.service';
Shopware.Application.addServiceProvider('acl', () => {
    return new AclService();
});";
    index_source(&idx, &registration_path, source);

    let services = idx.get_service("acl").unwrap();
    assert_eq!(services.len(), 1);
    assert_eq!(services[0].implementation_name, "AclService");
    assert_eq!(services[0].implementation_path, implementation_path);
}

#[test]
fn admin_fluent_services_keep_own_implementation() {
    let source = "
import FirstService from './first.service';
import SecondService from './second.service';
Application.addServiceProvider('first', () => new FirstService())
    .addServiceProvider('second', () => new SecondService());";
    let (services, _) = parse_admin_runtime_registries(
        &parse_js(source),
        "/project/Resources/app/administration/src/main.ts",
        &LineIndex::new(source),
    );
    assert_eq!(services.len(), 2);
    let by_name: HashMap<String, AdminService> =
        services.into_iter().map(|s| (s.name.clone(), s)).collect();
    assert_eq!(by_name["first"].implementation_name, "FirstService");
    assert_eq!(by_name["second"].implementation_name, "SecondService");
}

#[test]
fn admin_test_path_detects_unix_and_windows_test_directories() {
    assert!(crate::runtime_registry::is_admin_test_path(
        r"C:\project\src\Administration\Resources\app\administration\src\__tests__\store.ts"
    ));
    assert!(crate::runtime_registry::is_admin_test_path(
        "/project/src/__tests__/store.ts"
    ));
    assert!(!crate::runtime_registry::is_admin_test_path(
        r"C:\project\src\Administration\Resources\app\administration\src\store.ts"
    ));
}

#[test]
fn cms_config_keeps_literal_defaults_and_exact_definition_ranges() {
    use swlsp_indexer::Indexer;
    use swlsp_twig::{CmsConfigProvider, CmsValueKind};
    let root = temp_dir();
    let idx = new_indexer(root.path());
    let path = path_string(&admin_src(root.path()), "cms.js");
    let source = r#"Shopware.Service('cmsService').registerCmsElement({
        name: 'promo',
        defaultConfig: {
            'boxLayout': { source: 'static', value: 'standard' },
            [computed]: { value: true },
            active: { value: false },
            count: { value: 3 },
            ratio: { value: 1.25 },
            items: { value: [] },
            unknown: { value: choose() },
            empty: { value: null },
            unrelated: { label: 'title' }
        },
        defaultData: { data: { value: true } }
    });"#;
    index_source(&idx, &path, source);
    let config = idx.cms_config("promo").unwrap();
    let fields: Vec<_> = config
        .fields
        .iter()
        .map(|f| (&source[f.range], f.kind, f.default_value.as_deref()))
        .collect();
    assert_eq!(
        fields,
        [
            ("active", CmsValueKind::Boolean, Some("false")),
            ("boxLayout", CmsValueKind::String, Some("'standard'")),
            ("count", CmsValueKind::Integer, Some("3")),
            ("empty", CmsValueKind::Mixed, Some("null")),
            ("items", CmsValueKind::Array, None),
            ("ratio", CmsValueKind::Float, Some("1.25")),
            ("unknown", CmsValueKind::Mixed, None),
        ]
    );
    assert_eq!(&source[config.fields[1].value_range.unwrap()], "value");
    assert_eq!(&source[config.fields[1].source_range.unwrap()], "source");
    index_source(&idx, &path, "const unrelated = {};");
    assert!(idx.cms_config("promo").is_none());
    idx.close().unwrap();
}

#[test]
fn cms_config_follows_named_imports_and_local_spreads_across_updates() {
    use swlsp_indexer::Indexer;
    use swlsp_twig::CmsConfigProvider;
    let root = temp_dir();
    let path = path_string(&admin_src(root.path()), "cms.ts");
    let constants = path_string(&admin_src(root.path()), "config.constant.ts");
    let idx = new_indexer(root.path());
    index_source(
        &idx,
        &path,
        r#"
        import { IMAGE_DEFAULT_CONFIG as defaults } from './config.constant';
        Shopware.Service('cmsService').registerCmsElement({name: 'image', defaultConfig: defaults});
    "#,
    );
    let source = r#"const COMMON = { media: { value: null }, minHeight: { value: '340px' } };
        const IMAGE_DEFAULT_CONFIG = { ...COMMON, minHeight: { value: '12px' } };
        export { IMAGE_DEFAULT_CONFIG };"#;
    index_source(&idx, &constants, source);
    assert_eq!(
        idx.cms_constants
            .get_values_by_path_view(&constants)
            .unwrap()
            .len(),
        1
    );
    idx.close().unwrap();
    let idx = new_indexer(root.path());
    let config = idx.cms_config("image").unwrap();
    assert_eq!(config.path, constants);
    assert_eq!(config.fields.len(), 2);
    assert_eq!(config.fields[0].name, "media");
    assert_eq!(config.fields[1].default_value.as_deref(), Some("'12px'"));
    let live = "export const IMAGE_DEFAULT_CONFIG: Record<string, unknown> = { live: { value: true } } as const;";
    idx.update_live_document(
        &constants,
        Some(&parse_js(live)),
        live,
        Some(&LineIndex::new(live)),
    );
    let config = idx.cms_config("image").unwrap();
    assert_eq!(config.live_source.as_deref(), Some(live));
    assert_eq!(config.fields[0].name, "live");
    idx.remove_live_document(&constants);
    assert_eq!(idx.cms_config("image").unwrap().fields.len(), 2);
    index_source(&idx, &constants, live);
    assert_eq!(idx.cms_config("image").unwrap().fields[0].name, "live");
    idx.removed_files(&[constants]).unwrap();
    assert!(idx.cms_config("image").is_none());
    idx.close().unwrap();
}

#[test]
fn cms_block_slots_keep_static_keys_and_ranges_across_restarts() {
    use swlsp_indexer::Indexer;
    use swlsp_twig::CmsConfigProvider;
    let root = temp_dir();
    let cache = root.path().join("cache");
    let path = path_string(
        &admin_src(root.path()),
        "module/sw-cms/blocks/promo/index.ts",
    );
    let source = "Shopware.Service('cmsService').registerCmsBlock({
        name: 'promo', slots: { /* 🎨 */ 'left-image': { type: 'image' }, right: 'text',
            [dynamic]: 'other', fromVar: imported, dynamic: { type: name } }
    });";
    let idx = new_indexer(&cache);
    index_source(&idx, &path, source);
    let check = |idx: &AdminComponentIndexer| {
        let block = idx.cms_block("promo").unwrap();
        assert_eq!(block.path, path);
        assert_eq!(
            block.slots.keys().collect::<Vec<_>>(),
            ["left-image", "right"]
        );
        for (key, kind) in [("left-image", "image"), ("right", "text")] {
            let slot = &block.slots[key];
            assert_eq!(slot.element, kind);
            assert_eq!(
                &source[usize::from(slot.range.start())..usize::from(slot.range.end())],
                key
            );
        }
    };
    check(&idx);
    idx.close().unwrap();
    let idx = new_indexer(&cache);
    check(&idx);
    index_source(&idx, &path, &source.replace("right:", "'left-image':"));
    assert!(idx.cms_block("promo").is_none());
    index_source(&idx, &path, source);
    idx.removed_files(&[path]).unwrap();
    assert!(idx.cms_block("promo").is_none());
    idx.close().unwrap();
}
