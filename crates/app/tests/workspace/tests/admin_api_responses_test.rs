//! What services answer, known from the PHP controllers of their routes.

use super::admin_store_fields_test::Editor;
use super::support::{TestClient, workspace_server, write_file};
use serde_json::json;

/// One file for each namespace.
const PHP: [(&str, &str); 4] = [
    (
        "src/Response.php",
        r#"<?php declare(strict_types=1);
namespace Symfony\Component\HttpFoundation;
class Response { public const HTTP_BAD_REQUEST = 400; public function __construct(?string $content = '', int $status = 200) {} }
class JsonResponse extends Response { public function __construct(mixed $data = null, int $status = 200) {} }
"#,
    ),
    (
        "src/Struct.php",
        r#"<?php declare(strict_types=1);
namespace Shopware\Core\Framework\Struct;
trait JsonSerializableTrait { public function jsonSerialize(): array { return get_object_vars($this); } }
abstract class Struct implements \JsonSerializable { use JsonSerializableTrait; }
/** @template T */
abstract class Collection extends Struct {
    /** @return T|null */
    public function first() {}
    public function jsonSerialize(): array { return []; }
}
"#,
    ),
    (
        "src/UserDefinition.php",
        r#"<?php declare(strict_types=1);
namespace Shopware\Core\System\User;
use Shopware\Core\Framework\DataAbstractionLayer\EntityDefinition;
use Shopware\Core\Framework\DataAbstractionLayer\Field\StringField;
class UserDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'user';
    public function getEntityName(): string { return self::ENTITY_NAME; }
    public function getEntityClass(): string { return UserEntity::class; }
    protected function defineFields(): FieldCollection {
        return new FieldCollection([new StringField('username', 'username')]);
    }
}
"#,
    ),
    (
        "src/ReportController.php",
        r#"<?php declare(strict_types=1);
namespace Acme;
use Shopware\Core\Framework\Struct\Collection;
use Shopware\Core\Framework\Struct\Struct;
use Shopware\Core\System\User\UserDefinition;
use Symfony\Component\HttpFoundation\JsonResponse;
use Symfony\Component\HttpFoundation\Response;
use Symfony\Component\Routing\Attribute\Route;

class Update extends Struct { protected string $version = ''; private int $secret = 0; public ?\DateTimeInterface $date = null; }
/** @extends Collection<Update> */
class UpdateCollection extends Collection {}
class Report extends Struct {
    private int $pages = 0;
    public function jsonSerialize(): array { return ['pageCount' => $this->pages]; }
}
class Plain { public string $shown = ''; protected string $hidden = ''; }

class ReportController {
    public function __construct(private readonly UserDefinition $definition) {}

    #[Route(path: '/api/_action/report', name: 'api.1', methods: ['GET'])]
    public function report(): JsonResponse {
        if (rand()) { return new JsonResponse(['failure' => 'x'], Response::HTTP_BAD_REQUEST); }
        if (rand()) { return new JsonResponse(['reason' => 'x']); }
        $data = ['total' => 1, 'rows' => [['label' => 'x']]];
        return new JsonResponse($data);
    }

    #[Route(path: '/api/_action/report', name: 'api.2', methods: ['POST'])]
    public function create(): JsonResponse { return new JsonResponse(['created' => true]); }

    #[Route(path: '/api/_action/report/{id}/updates', name: 'api.3', methods: ['GET'])]
    public function updates(): JsonResponse { return $this->answer(new UpdateCollection()); }

    private function answer(UpdateCollection $updates): JsonResponse {
        $response = new JsonResponse(['updates' => $updates, 'plain' => new Plain()]);
        return $response;
    }

    #[Route(path: '/api/_info/me', name: 'api.4', methods: ['GET'])]
    public function me($request, $context, $factory): Response {
        return $factory->createDetailResponse(new Criteria(), $this->load(), $this->definition, $request, $context);
    }

    #[Route(path: '/api/_action/report/{id}/{format}', name: 'api.10', methods: ['GET'])]
    public function format(): Response {
        return new JsonResponse(json_encode(['report' => new Report()]), 200, [], true);
    }

    #[Route(path: '/api/_action/{any}/{thing}', name: 'api.11', methods: ['GET'])]
    public function anything(): Response { return new JsonResponse(['anything' => 1]); }

    #[Route(path: '/api/_action/empty', name: 'api.12', methods: ['POST'])]
    public function nothing(): Response { return new Response('', 204); }

    #[Route(path: '/api/_action/opaque', name: 'api.5', methods: ['GET'])]
    public function opaque(): Response { return $this->elsewhere(); }
}
"#,
    ),
];

const SERVICE: &str = "import ApiService from 'src/core/service/api.service';
class ReportService extends ApiService {
    constructor(httpClient, loginService, apiEndpoint = 'report') {
        super(httpClient, loginService, apiEndpoint);
    }
    load() {
        return this.httpClient.get('/_action/report', {}).then((response) => {
            return ApiService.handleResponse(response);
        });
    }
    create() {
        const route = `/_action/${this.getApiBasePath()}`;
        return this.httpClient.post(route, {}).then((response) => response.data);
    }
    updates(id) {
        return this.httpClient.get(`_action/report/${id}/updates`);
    }
    typed() {
        return this.httpClient.get('/_action/report').then((r) => ApiService.handleResponse<Typed>(r));
    }
    user() {
        return this.httpClient.get('/_info/me').then((response) => ApiService.handleResponse(response));
    }
    rawUser() {
        return this.httpClient.get('/_info/me').then((response) => response.data);
    }
    format(id, format) {
        const url = `${this.getApiBasePath(id, '_action')}/${format}`;
        return this.httpClient.get(url).then(ApiService.handleResponse.bind(this));
    }
    /**
     * @returns {Promise<T>}
     */
    documented() {
        return this.httpClient.get('_action/report').then((response) => response.data);
    }
    nothing() {
        return this.httpClient.post('/_action/empty').then((response) => response.data);
    }
    opaque() {
        return this.httpClient.get('/_action/opaque').then((response) => response.data);
    }
}
export default ReportService;
";

const SCRIPT: &str = "Shopware.Component.register('sw-view', {
    template: '',
    inject: ['reportService'],
    data() { return { user: null }; },
    methods: {
        async load() {
            const user = await this.reportService.user();
            this.user = user.data;
        },
        async show() { %; },
    },
});
";

fn with_view(test: impl FnOnce(&Editor)) {
    let project = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = project.path();
    write_file(
        root,
        "composer.json",
        r#"{"require":{"shopware/core":"6.7.0.0"}}"#,
    );
    for (path, source) in PHP {
        write_file(root, path, source);
    }
    let admin = "src/Administration/Resources/app/administration/src";
    let script = SCRIPT.replace('%', "1");
    for (path, source) in [
        (
            "core/service/api.service.ts",
            "class ApiService { getBasicHeaders() { return {}; } }\nexport default ApiService;\n",
        ),
        ("service/report.service.js", SERVICE),
        (
            "main.js",
            "import ReportService from './service/report.service';
Shopware.Application.addServiceProvider('reportService', () => new ReportService());
",
        ),
        ("view/index.js", &script),
    ] {
        write_file(root, &format!("{admin}/{path}"), source);
    }
    let server = workspace_server(root, cache.path());
    let client = TestClient::start(&server);
    client.initialize(root, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let path = root.join(admin).join("view/index.js");
    test(&Editor::open(&client, &path, SCRIPT.to_owned()));
}

#[test]
fn service_results_have_the_fields_the_controller_answers() {
    with_view(|view| {
        for (code, present, absent) in [
            ("(await this.reportService.load()).|", "total", "failure"),
            // Another `return` of the same action.
            ("(await this.reportService.load()).|", "reason", "created"),
            (
                "(await this.reportService.load()).rows[0].|",
                "label",
                "total",
            ),
            (
                "this.reportService.load().then(({ rows }) => { rows.forEach((row) => row.|); });",
                "label",
                "total",
            ),
            // The method of the request decides between two actions.
            ("(await this.reportService.create()).|", "created", "total"),
            // Without anything reading it, the body is under `data`.
            (
                "(await this.reportService.updates(1)).|",
                "status",
                "updates",
            ),
            (
                "const response = await this.reportService.updates(1);\nresponse.data.updates[0].|",
                "version",
                "secret",
            ),
            (
                "const { data } = await this.reportService.updates(1);\ndata.plain.|",
                "shown",
                "hidden",
            ),
            (
                "(await this.reportService.user()).data.|",
                "username",
                "total",
            ),
            ("this.user.|", "username", "total"),
            // Text the controller encoded itself, and an own `jsonSerialize()`.
            (
                "(await this.reportService.format(1, 'pdf')).report.|",
                "pageCount",
                "pages",
            ),
            (
                "(await this.reportService.documented()).|",
                "total",
                "created",
            ),
        ] {
            view.check(code, present, absent);
        }
    });
}

#[test]
fn unclear_responses_offer_nothing() {
    with_view(|view| {
        // JSON:API documents have other fields until `handleResponse()`
        // reads them, and a stated type wins.
        for method in ["rawUser", "opaque", "nothing", "typed"] {
            let code = format!("(await this.reportService.{method}()).|");
            for label in ["data", "total", "username"] {
                assert!(!view.offers(&code, label), "{method} offers {label}");
            }
        }
    });
}

#[test]
fn a_service_method_shows_what_it_answers() {
    with_view(|view| {
        let hover = view
            .ask("hover", "this.reportService.cre|ate()")
            .to_string();
        assert!(hover.contains("created: boolean"), "{hover}");
        let definition = view.ask("definition", "(await this.reportService.create()).crea|ted");
        let definition = definition.to_string();
        assert!(definition.contains("ReportController.php"), "{definition}");
    });
}
