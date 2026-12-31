//! What services and their methods offer in Administration scripts.

use super::admin_store_fields_test::Editor;
use super::support::{TestClient, file_uri, workspace_server, write_file};
use serde_json::json;

const GLOBAL_TYPES: &str = "import type { NoticeService } from 'src/app/service/notice.service';
declare global {
    interface ServiceContainer {
        noticeService: NoticeService;
        mediaService: $TSFixMe;
        partService: { first(): string };
    }
}
";

const API_SERVICE: &str = "class ApiService {
    client: HttpClient = {} as HttpClient;
    getBasicHeaders(additional = {}) { return { Accept: 'x', additional }; }
    static handleResponse(response) { return response.data; }
}
export default ApiService;
";

const MEDIA_SERVICE: &str = "import ApiService from '../api.service';
class MediaService extends ApiService {
    constructor(httpClient) { super(httpClient); this.name = 'mediaService'; }
    rename(id) { return this.httpClient.post(id).then((r) => ApiService.handleResponse(r)); }
    inside() { return %; }
}
export default MediaService;
";

const NOTICE_SERVICE: &str = "import ApiService from 'src/core/service/api.service';
export interface Notice { title: string; seen: boolean }
export class NoticeService extends ApiService {
    private cached: Notice[] = [];
    load(): Promise<Notice> { return this.cached[0]; }
    request(id: string) {
        return this.httpClient.get<Notice[]>(id).then((r) => ApiService.handleResponse(r));
    }
    all(): Notice[] { return this.cached; }
}
";

const MAIN: &str = "import createMenu from './app/service/menu.service';
import PartService from './app/service/part.service';
const { Application } = Shopware;
Application.addServiceProvider('menuService', () => createMenu())
    .addServiceProvider('partService', () => new PartService())
    .addServiceProvider('inlineService', () => ({ inline() {} }));
";

const SCRIPT: &str = "import template from './view.html.twig';
Shopware.Component.register('sw-view', {
    template,
    inject: ['mediaService', 'noticeService', 'menuService', 'partService', 'inlineService', 'foreign'],
    data() { return { notice: null }; },
    computed: {
        notices() { return this.noticeService.all(); },
    },
    methods: {
        async load() { this.notice = await this.noticeService.load(); },
        async show() { %; },
    },
});
";

fn with_project(test: impl FnOnce(&TestClient, &std::path::Path)) {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    let admin = "src/Administration/Resources/app/administration/src";
    for (path, source) in [
        ("global.types.ts", GLOBAL_TYPES),
        ("core/service/api.service.ts", API_SERVICE),
        (
            "core/service/api/media.api.service.js",
            &MEDIA_SERVICE.replace('%', "1"),
        ),
        ("app/service/notice.service.ts", NOTICE_SERVICE),
        (
            "app/service/menu.service.js",
            "export default function createMenu() {
    return { getEntries };
    function getEntries() { return []; }
}
",
        ),
        (
            "app/service/part.service.js",
            "export default class { first() { return 'x'; } second() { return 1; } }\n",
        ),
        ("main.js", MAIN),
        ("view/index.js", &SCRIPT.replace('%', "1")),
        ("view/view.html.twig", "{{ notice.title }}"),
        ("helper.js", "1"),
    ] {
        write_file(root, &format!("{admin}/{path}"), source);
    }
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    test(&client, &root.join(admin));
}

#[test]
fn injected_services_offer_their_members() {
    with_project(|client, admin| {
        let view = Editor::open(client, &admin.join("view/index.js"), SCRIPT.to_owned());
        for (code, present, absent) in [
            // `$TSFixMe` in the container, so the class counts.
            ("this.mediaService.|", "rename", "handleResponse"),
            // From the class it extends, in another file.
            ("this.mediaService.|", "getBasicHeaders", "load"),
            ("this.noticeService.|", "load", "cached"),
            // A function returning an object.
            ("this.menuService.|", "getEntries", "load"),
            // The container declares only a part.
            ("this.partService.|", "second", "load"),
            ("this.inlineService.|", "inline", "load"),
            ("(await this.noticeService.load()).|", "title", "load"),
            (
                "const notice = await this.noticeService.load();\nnotice.|",
                "seen",
                "load",
            ),
            (
                "this.noticeService.load().then((notice) => { notice.| });",
                "title",
                "load",
            ),
            (
                "this.noticeService.request('a').then((list) => { list[0].| });",
                "title",
                "load",
            ),
            // Nothing says what this one holds, but it is a promise.
            ("this.mediaService.rename(1).|", "then", "title"),
            ("this.notices.forEach((entry) => entry.|);", "title", "load"),
            ("this.notice.|", "title", "load"),
        ] {
            view.check(code, present, absent);
        }
    });
}

#[test]
fn services_are_known_without_a_component() {
    with_project(|client, admin| {
        let helper = Editor::open(client, &admin.join("helper.js"), "%\n".to_owned());
        for (code, present, absent) in [
            ("Shopware.Service('mediaService').|", "rename", "load"),
            (
                "const { Service } = Shopware;\nService('menuService').|",
                "getEntries",
                "load",
            ),
            (
                "const { Application } = Shopware;\nApplication.getContainer('service').noticeService.|",
                "load",
                "rename",
            ),
            (
                "const notices = Shopware.Service('noticeService');\nnotices.|",
                "all",
                "rename",
            ),
            (
                "Shopware.Service('noticeService').all()[0].|",
                "title",
                "load",
            ),
        ] {
            helper.check(code, present, absent);
        }
    });
}

#[test]
fn this_in_a_class_offers_its_members() {
    with_project(|client, admin| {
        let path = admin.join("core/service/api/media.api.service.js");
        let service = Editor::open(client, &path, MEDIA_SERVICE.to_owned());
        for (code, present, absent) in [
            ("this.|", "rename", "handleResponse"),
            ("this.|", "getBasicHeaders", "load"),
            ("this.getBasicHeaders().|", "Accept", "rename"),
            ("[1].map(() => { this.| })", "rename", "load"),
        ] {
            service.check(code, present, absent);
        }
        // `this` is another object here.
        for code in ["{ a() { return this.|; } }", "function () { this.| }"] {
            assert!(!service.offers(code, "rename"), "{code}");
        }
    });
}

#[test]
fn unsaved_changes_of_a_service_count() {
    with_project(|client, admin| {
        let view = Editor::open(client, &admin.join("view/index.js"), SCRIPT.to_owned());
        view.check("this.mediaService.|", "rename", "move");
        client.open(
            &file_uri(&admin.join("core/service/api/media.api.service.js")),
            1,
            &MEDIA_SERVICE.replace("rename(", "move(").replace('%', "1"),
        );
        view.check("this.mediaService.|", "move", "rename");
    });
}
