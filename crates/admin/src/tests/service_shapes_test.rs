use super::support::*;
use crate::*;

const PATH: &str = "/project/src/Administration/Resources/app/administration/src/core/service/api/media.api.service.js";

fn declarations(path: &str, source: &str) -> Vec<AdminTypeDeclaration> {
    parse_admin_script_types(path, &parse_js(source), source, &LineIndex::new(source)).declarations
}

fn members(declaration: &AdminTypeDeclaration) -> Vec<(&str, &str)> {
    declaration
        .members
        .iter()
        .map(|member| (member.name.as_str(), member.type_.as_str()))
        .collect()
}

#[test]
fn a_class_is_a_type_with_its_public_members() {
    let source = "import ApiService from '../api.service';
class MediaService<T extends object> extends ApiService<T> implements Service {
    static VERSION = 1;
    url: string = 'x';
    callback?: (id: string) => void;
    cache = reactive<Record<string, Item | null>>({});
    #hidden = 1;
    private secret = 1;
    constructor(client, login: LoginService) {
        super(client, login, 'media');
        this.name = 'mediaService';
        this.login = login;
        if (client) { this.later = 1; }
    }
    /** Loads one (or none). */
    load(id: string): Promise<Item> { return this.client.get(id); }
    get size() { return 1; }
    set size(value) {}
    static create() {}
    run = (a) => 'x';
}
export default MediaService;
";
    let declarations = declarations(PATH, source);
    let [class] = declarations.as_slice() else {
        panic!("{declarations:?}");
    };
    assert_eq!(class.name, "MediaService");
    assert_eq!(class.extends, ["ApiService<T>"]);
    assert!(class.default && class.open && class.module_value);
    assert_eq!(
        members(class),
        [
            ("cache", ""),
            ("callback", "(id: string) => void"),
            ("load", "(id: string) => Promise<Item>"),
            ("login", "LoginService"),
            ("name", "string"),
            ("run", "(a) => string"),
            ("size", "number"),
            ("url", "string"),
        ]
    );
    let load = &class.members[2];
    assert_eq!(load.documentation, "Loads one (or none).");
    assert_eq!(load.definition_line, 16);

    let services = parse_admin_api_services(&parse_js(source), PATH, &LineIndex::new(source));
    assert_eq!(services.len(), 1);
    assert_eq!(services[0].name, "mediaService");
    assert_eq!(services[0].implementation_name, "MediaService");
    // Extensions register their API services.
    let plugin = PATH.replace("Administration/Resources", "Plugin/src/Resources");
    assert!(
        parse_admin_api_services(&parse_js(source), &plugin, &LineIndex::new(source)).is_empty()
    );
}

#[test]
fn requests_resolve_to_what_they_say() {
    for (body, expected) in [
        (
            "return this.httpClient.get<{ data: Item }>(url).then((r) => ApiService.handleResponse(r));",
            "Promise<{ data: Item }>",
        ),
        (
            "return this.httpClient.get<Item>(url).then((response) => response.data);",
            "Promise<Item>",
        ),
        (
            "return this.httpClient.get(url).then((r) => ApiService.handleResponse(r));",
            "Promise<unknown>",
        ),
        (
            "return this.httpClient.get<Item>(url);",
            "Promise<{ data: Item; status: number; statusText: string; headers: unknown; [key: string]: unknown }>",
        ),
        (
            "return cache.query<Item>({ fn: 1 }).then((data) => { return { data, count: 1 }; }).catch((e) => {});",
            "Promise<{ data: unknown; count: number }>",
        ),
        (
            "return cache.load().then(() => { return { ...rest }; });",
            "Promise<unknown>",
        ),
        (
            "return new Promise((resolve) => resolve());",
            "Promise<unknown>",
        ),
        ("return first < second;", "boolean"),
        ("return first<Second>(third);", "unknown"),
        ("return 'text';", "string"),
        (
            "return { id: 'x', given };",
            "{ id: string; given: unknown }",
        ),
        ("return { ...given };", "Object"),
        ("return this.items;", "unknown"),
    ] {
        let source = format!("export default class A {{ run() {{ {body} }} }}");
        let declarations = declarations(PATH, &source);
        assert_eq!(
            members(&declarations[0]),
            [("run", format!("() => {expected}").as_str())],
            "{body}"
        );
        let source = source.replace("run()", "async run()");
        let declarations = self::declarations(PATH, &source);
        let promise = if expected.starts_with("Promise<") {
            expected.to_owned()
        } else {
            format!("Promise<{expected}>")
        };
        assert_eq!(
            members(&declarations[0]),
            [("run", format!("() => {promise}").as_str())],
            "async {body}"
        );
    }
}

#[test]
fn a_default_exported_factory_is_the_service_it_returns() {
    for (source, name) in [
        (
            "export default function createMenu(modules) {
    const title = 'x';
    return { load, title, reset() {}, other };
    function load(id) { return 1; }
}",
            "createMenu",
        ),
        (
            "const createMenu = () => ({ load, title: 'x', reset: () => {}, other });
/** (a) */
function load(id) { return 1; }
export default createMenu;",
            "createMenu",
        ),
        (
            "export default { load(id) { return 1; }, title: 'x', reset() {}, other };",
            "default",
        ),
    ] {
        let declarations = declarations(PATH, source);
        let [service] = declarations.as_slice() else {
            panic!("{source}: {declarations:?}");
        };
        assert_eq!(service.name, name);
        assert!(service.default);
        let members = members(service);
        assert_eq!(members[0], ("load", "(id) => number"), "{source}");
        assert_eq!(members[1], ("title", "string"), "{source}");
        assert_eq!(members[2].0, "reset", "{source}");
        assert_eq!(members[3], ("other", ""), "{source}");
    }
    let typed = declarations(
        PATH,
        "export default function create(): LoginService { return x; }",
    );
    assert_eq!(typed[0].alias, "LoginService");
    for source in [
        "export default { template, methods: { a() {} }, created() {} };",
        "export default { path: 'x', name: 'y' };",
        "export default Shopware.Component.wrapComponentConfig({ a() {} });",
        "export const a = 1;",
    ] {
        assert!(declarations(PATH, source).is_empty(), "{source}");
    }
}

#[test]
fn registrations_name_the_class_of_a_service() {
    let source = "import Loader from './loader';
let cached: Cached;
const single = new Single();
Application.addServiceProvider('cached', () => { return cached; });
Application.addServiceProvider('single', () => single);
Application.addServiceProvider('inline', () => { return { run() { return new Other(); } }; });
/** Registers a service (the common case). */
function register(name: string, ServiceClass: any): void {
    Application.addServiceProvider(name, (container) => new ServiceClass(container.a));
}
register('loader', Loader);
other('nothing', Loader);
";
    let root = parse_js(source);
    let line_index = LineIndex::new(source);
    let (services, _) = parse_admin_runtime_registries(&root, PATH, &line_index);
    let names: Vec<(&str, &str)> = services
        .iter()
        .map(|service| (service.name.as_str(), service.implementation_name.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            ("cached", "Cached"),
            ("single", "Single"),
            ("inline", "Inline"),
            ("loader", "Loader"),
        ]
    );
    assert!(filepath::to_slash(&services[3].implementation_path).contains("/loader"));
    let declarations = declarations(PATH, source);
    assert_eq!(declarations[0].name, "Inline");
    assert_eq!(members(&declarations[0]), [("run", "() => unknown")]);
}
