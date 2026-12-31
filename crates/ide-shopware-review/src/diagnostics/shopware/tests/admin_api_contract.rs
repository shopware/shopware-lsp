//! Administration requests checked against the controller of their route.

use std::sync::Arc;

use swlsp_ide::inspections::REWRITE_NODE_FIX_ID;
use swlsp_ide::inspections::test_support::{check_diagnostics, check_fix};
use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::Inspection;
use swlsp_php::PhpIndex;
use swlsp_symfony::RouteIndexer;
use swlsp_uriutil::{file_uri, filepath};
use tempfile::TempDir;

use super::php_api_contract::{FRAMEWORK, HEADER};
use crate::api_service::{client_update, controller_named};
use crate::inspections::{
    ADD_API_TYPE_MEMBER_FIX_ID, UPDATE_API_CLIENT_FIX_ID, new_admin_api_contract,
};

struct Project {
    _root: TempDir,
    _cache: TempDir,
    inspection: Arc<dyn Inspection>,
    uri: String,
    php: PhpIndex,
}

fn project() -> Project {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let base = root.path().to_str().unwrap();
    let source = format!(
        r"{HEADER}
class ImportPayload
{{
    public function __construct(
        public string $profileId,
        public ?int $limit = null,
    ) {{}}
}}

#[Route(defaults: [PlatformRequest::ATTRIBUTE_ROUTE_SCOPE => [ApiRouteScope::ID]])]
class SwagController
{{
    #[Route(path: '/api/_action/swag/run', name: 'api.action.swag.run', methods: ['POST'])]
    public function run(Request $request): JsonResponse
    {{
        $name = (string) $request->request->get('name');
        $dryRun = $request->request->getBoolean('dryRun');
        $limit = $request->query->getInt('limit', 10);

        return new JsonResponse(['count' => 3, 'done' => $dryRun]);
    }}

    #[Route(path: '/api/_action/swag/import', name: 'api.action.swag.import', methods: ['POST'])]
    public function import(#[MapRequestPayload] ImportPayload $payload): Response
    {{
        return new Response(null, Response::HTTP_NO_CONTENT);
    }}

    #[Route(path: '/api/_action/swag/resolved', name: 'api.action.swag.resolved', methods: ['POST'])]
    public function resolved(#[MapRequestPayload(resolver: ImportResolver::class)] ImportPayload $payload): Response
    {{
        return new Response(null, Response::HTTP_NO_CONTENT);
    }}

    #[Route(path: '/api/_action/swag/forward', name: 'api.action.swag.forward', methods: ['POST'])]
    public function forward(RequestDataBag $data): JsonResponse
    {{
        $data->get('id');

        return $this->service->forward($data);
    }}

    #[Route(path: '/api/_action/swag/upload', name: 'api.action.swag.upload', methods: ['POST'])]
    public function upload(Request $request): JsonResponse
    {{
        $name = $request->query->getString('fileName', '');

        return $this->service->upload($request, $name);
    }}
}}"
    );
    let php = PhpIndex::open(cache.path().join("php"), None).unwrap();
    let routes = RouteIndexer::new(cache.path().join("routes"), None).unwrap();
    for (path, source) in FRAMEWORK {
        php.index(&ParsedFile::new(*path, source.as_bytes().to_vec()))
            .unwrap();
    }
    let controller = filepath::join(&[base, "src/Controller/SwagController.php"]);
    std::fs::create_dir_all(root.path().join("src/Controller")).unwrap();
    std::fs::write(&controller, &source).unwrap();
    let file = ParsedFile::new(controller, source.into_bytes());
    php.index(&file).unwrap();
    routes.index(&file).unwrap();
    Project {
        inspection: new_admin_api_contract(Some(Arc::new(routes)), Some(php.clone())),
        php,
        uri: file_uri(&filepath::join(&[
            base,
            "src/Resources/app/administration/src/service/swag.api.service.ts",
        ])),
        _root: root,
        _cache: cache,
    }
}

#[test]
fn request_keys_are_checked_against_what_the_controller_reads() {
    let project = project();
    let (_, problems) = check_diagnostics(
        &*project.inspection,
        &project.uri,
        r"type RunPayload = {
    name: string;
    dryRun?: boolean;
    {|admin.api.request-unknown-key:force: boolean;|}
};

type ImportPayload = {
    limit?: number;
};

class SwagApiService extends ApiService {
    run(payload: RunPayload) {
        return this.httpClient.post('/_action/swag/run', payload, {
            params: { limit: 5, {|admin.api.request-unknown-key:page|}: 1 },
        });
    }

    literal(name) {
        const payload = { {|admin.api.request-unknown-key:nam|}: name };
        return this.httpClient.post('/_action/swag/run', {|admin.api.request-missing-key:payload|});
    }

    spread(name, rest) {
        return this.httpClient.post('/_action/swag/run', { ...rest });
    }

    import(payload: ImportPayload) {
        return this.httpClient.post('/_action/swag/import', {|admin.api.request-missing-key:payload|});
    }

    // The controller hands the bag on: any key may be read.
    forward() {
        return this.httpClient.post('/_action/swag/forward', { other: 1 });
    }

    // The controller hands the request on: any query key may be read.
    upload(data) {
        return this.httpClient.post('/_action/swag/upload', data, { params: { extension: 'png' } });
    }

    // A resolver of its own takes a request of another form.
    resolved() {
        return this.httpClient.post('/_action/swag/resolved', { id: 1 });
    }

    unknown(payload) {
        return this.httpClient.post('/_action/swag/run', payload);
    }
}
",
    );
    assert_eq!(
        problems
            .iter()
            .map(|problem| problem.message.as_str())
            .collect::<Vec<_>>(),
        [
            "SwagController::run does not read the payload key 'force'",
            "SwagController::run does not read the query key 'page'",
            "SwagController::run does not read the payload key 'nam'",
            "SwagController::run reads the payload key 'name', which is not sent",
            "SwagController::import reads the payload key 'profileId', which is not sent",
        ]
    );
}

const RESPONSE: &str = r"type RunResponse = {
    count: {|admin.api.response-type:string|};
    done: boolean;
    {|admin.api.response-type:total: number;|}
};

class SwagApiService extends ApiService {
    public async run(): Promise<RunResponse> {
        const response = await this.httpClient.post('/_action/swag/run', { name: 'a' });

        return ApiService.handleResponse(response) as RunResponse;
    }
}
";

#[test]
fn declared_response_type_is_checked_and_fixed() {
    let project = project();
    let (_, problems) = check_diagnostics(&*project.inspection, &project.uri, RESPONSE);
    assert_eq!(
        problems
            .iter()
            .map(|problem| problem.message.as_str())
            .collect::<Vec<_>>(),
        [
            "SwagController::run answers 'count' as number, not string",
            "SwagController::run does not answer the key 'total'",
        ]
    );
    let fixed = |before: &str, after: &str| {
        check_fix(
            &*project.inspection,
            &project.uri,
            before,
            REWRITE_NODE_FIX_ID,
            after,
        )
        .title
    };
    let plain = RESPONSE
        .replace("{|admin.api.response-type:", "")
        .replace("|}", "");
    assert_eq!(
        fixed(
            &RESPONSE.replace(
                "{|admin.api.response-type:total: number;|}",
                "total: number;"
            ),
            &plain.replace("count: string", "count: number"),
        ),
        "Change the type to number"
    );
    assert_eq!(
        fixed(
            &RESPONSE.replace("{|admin.api.response-type:string|}", "string"),
            &plain.replace("    total: number;\n", ""),
        ),
        "Remove 'total' from the type"
    );
}

#[test]
fn a_missing_key_is_added_to_the_declared_type() {
    let project = project();
    let service = |declaration: &str, marked: bool| {
        let argument = if marked {
            "{|admin.api.request-missing-key:payload|}"
        } else {
            "payload"
        };
        format!(
            "{declaration}

class SwagApiService extends ApiService {{
    import(payload: ImportPayload) {{
        return this.httpClient.post('/_action/swag/import', {argument});
    }}
}}
"
        )
    };
    let cases = [
        (
            "type ImportPayload = {\n    limit?: number;\n};",
            "type ImportPayload = {\n    limit?: number;\n    profileId: string;\n};",
        ),
        // The separator and a missing one follow the type.
        (
            "interface ImportPayload {\n  limit?: number,\n  page?: number\n}",
            "interface ImportPayload {\n  limit?: number,\n  page?: number,\n  profileId: string,\n}",
        ),
        (
            "type ImportPayload = { limit?: number };",
            "type ImportPayload = { limit?: number; profileId: string };",
        ),
        (
            "type ImportPayload = {};",
            "type ImportPayload = { profileId: string };",
        ),
        (
            "type ImportPayload = {\n};",
            "type ImportPayload = {\n    profileId: string;\n};",
        ),
    ];
    for (before, after) in cases {
        let fix = check_fix(
            &*project.inspection,
            &project.uri,
            &service(before, true),
            ADD_API_TYPE_MEMBER_FIX_ID,
            &service(after, false),
        );
        assert_eq!(fix.title, "Add 'profileId' to the type ImportPayload");
    }
}

#[test]
fn a_literal_request_has_no_fix_for_a_missing_key() {
    let project = project();
    let (_, problems) = check_diagnostics(
        &*project.inspection,
        &project.uri,
        "class SwagApiService extends ApiService {
    import() {
        return this.httpClient.post('/_action/swag/import', {|admin.api.request-missing-key:{ limit: 1 }|});
    }
}
",
    );
    assert_eq!(problems.len(), 1);
    assert!(
        !format!("{:?}", problems[0].payload).contains("insertAt"),
        "{:?}",
        problems[0].payload
    );
}

const CLIENT_CONTROLLER: &str = r"<?php
namespace Swag\Example\Controller;

use Shopware\Core\Framework\Routing\ApiRouteScope;
use Shopware\Core\PlatformRequest;
use Symfony\Component\HttpFoundation\JsonResponse;
use Symfony\Component\HttpFoundation\Request;
use Symfony\Component\Routing\Attribute\Route;

#[Route(defaults: [PlatformRequest::ATTRIBUTE_ROUTE_SCOPE => [ApiRouteScope::ID]])]
class ClientController
{
    #[Route(path: '/api/_action/client/run', name: 'api.action.client.run', methods: ['POST'])]
    public function run(Request $request): JsonResponse
    {
        $name = (string) $request->request->get('name');
        $dryRun = $request->request->getBoolean('dryRun');

        return new JsonResponse(['count' => 3, 'done' => $dryRun]);
    }

    #[Route(path: '/api/_action/client/{id}', name: 'api.action.client.status', methods: [Request::METHOD_GET])]
    public function status(string $id): JsonResponse
    {
        return new JsonResponse(['running' => true, 'id' => $id]);
    }
}
";
const CLIENT_TAG: &str =
    "@admin-api-client {|admin.api.client-outdated:Swag\\Example\\Controller\\ClientController|}";

fn client_project() -> Project {
    let mut project = project();
    let path = project
        ._root
        .path()
        .join("src/Controller/ClientController.php");
    std::fs::write(&path, CLIENT_CONTROLLER).unwrap();
    let php = PhpIndex::open(project._cache.path().join("client"), None).unwrap();
    let controller = path.to_str().unwrap().to_owned();
    for (path, source) in FRAMEWORK
        .iter()
        .copied()
        .chain([(controller.as_str(), CLIENT_CONTROLLER)])
    {
        php.index(&ParsedFile::new(path, source.as_bytes().to_vec()))
            .unwrap();
    }
    let routes = RouteIndexer::new(project._cache.path().join("client-routes"), None).unwrap();
    project.inspection = new_admin_api_contract(Some(Arc::new(routes)), Some(php.clone()));
    project.php = php;
    project
}

/// The message on the tag of `before`, and the file after the fix.
fn updated(project: &Project, before: &str) -> (String, String) {
    let (document, problems) = check_diagnostics(&*project.inspection, &project.uri, before);
    let controller =
        controller_named(&project.php, "Swag\\Example\\Controller\\ClientController").unwrap();
    let after = client_update(&document, &[controller])
        .unwrap()
        .unwrap()
        .source;
    check_fix(
        &*project.inspection,
        &project.uri,
        before,
        UPDATE_API_CLIENT_FIX_ID,
        &after,
    );
    // Nothing is left to update.
    check_diagnostics(&*project.inspection, &project.uri, &after);
    (problems[0].message.clone(), after)
}

/// The generated file, with the tag marked as outdated.
fn outdated(generated: &str) -> String {
    generated.replace(
        "@admin-api-client Swag\\Example\\Controller\\ClientController",
        CLIENT_TAG,
    )
}

#[test]
fn a_tagged_file_is_generated_from_its_controller() {
    let project = client_project();
    let (message, generated) = updated(
        &project,
        &format!("/**\n * Licence.\n */\n\n/** {CLIENT_TAG} */\n"),
    );
    assert_eq!(
        message,
        "The service is not generated from ClientController yet"
    );
    assert!(
        generated.starts_with("/**\n * Licence.\n */\n\nconst { ApiService }"),
        "{generated}"
    );
    for part in [
        "export type RunPayload = {\n    name: string;\n    dryRun?: boolean;\n};",
        " * @admin-api-client Swag\\Example\\Controller\\ClientController\n",
        "export default class ClientApiService extends ApiService {",
        "public async status(id: string",
        "clientApiService: ClientApiService;",
    ] {
        assert!(generated.contains(part), "{part}\n{generated}");
    }

    // Prettier with other options changes nothing that counts.
    check_diagnostics(
        &*project.inspection,
        &project.uri,
        &generated.replace('\'', "\"").replace("    ", "  ").replace(
            "payload: RunPayload, additionalHeaders",
            "\n  payload: RunPayload,\n  additionalHeaders",
        ),
    );
}

#[test]
fn an_outdated_service_is_updated_and_keeps_what_is_written_by_hand() {
    let project = client_project();
    let (_, generated) = updated(&project, &format!("// {CLIENT_TAG}\n"));

    // Each difference on its own leads back to the generated file.
    let status = generated.find("\n    /**\n     * GET").unwrap();
    let status_end = generated[status..].find("\n    }\n").unwrap() + status + 7;
    let without_status = format!("{}{}", &generated[..status], &generated[status_end..]);
    let old_action = format!(
        "{}\n    /**\n     * DELETE /api/_action/client/gone\n     */\n    public async gone(): Promise<void> {{\n        await this.httpClient.delete('/_action/client/gone');\n    }}\n{}",
        &generated[..status],
        &generated[status..],
    );
    for (before, message) in [
        (without_status, "status() is missing"),
        (old_action, "gone() has no action"),
        (
            generated.replace("    count: number;\n", ""),
            "run() is outdated",
        ),
        (
            generated.replace("'/_action/client/run'", "'/_action/client/old'"),
            "run() is outdated",
        ),
    ] {
        let (found, after) = updated(&project, &outdated(&before));
        assert_eq!(
            found,
            format!("The service does not match ClientController: {message}")
        );
        assert_eq!(after, generated, "{message}");
    }

    // A method of its own, a type and an action written by hand stay.
    let own = generated
        .replace(
            "/**\n * Gateway",
            "export type Own = { run: RunResponse };\n\n/**\n * Gateway",
        )
        .replace(
            "    /**\n     * GET /api/_action/client/{id}\n     */\n",
            "    /** Runs twice. */\n    async twice(payload: RunPayload): Promise<RunResponse> {\n        await this.run(payload);\n\n        return this.run(payload);\n    }\n\n    // Without the route in its comment.\n",
        );
    check_diagnostics(&*project.inspection, &project.uri, &own);
    let (message, after) = updated(
        &project,
        &outdated(&own.replace("    done: boolean;\n", "")),
    );
    assert_eq!(
        message,
        "The service does not match ClientController: run() is outdated"
    );
    assert_eq!(after, own);
}

#[test]
fn a_tag_has_to_name_a_controller() {
    let project = client_project();
    for (source, message) in [
        (
            "// {|admin.api.client-controller:@admin-api-client|}\n",
            "Name the PHP controller this service is generated from",
        ),
        (
            "/** @admin-api-client {|admin.api.client-controller:Swag\\Example\\Other|} */\n",
            "Swag\\Example\\Other is no controller with Admin API actions",
        ),
    ] {
        let (_, problems) = check_diagnostics(&*project.inspection, &project.uri, source);
        assert_eq!(problems[0].message, message);
    }
    // Only a comment is a tag.
    check_diagnostics(
        &*project.inspection,
        &project.uri,
        "const tag = '@admin-api-client Swag\\\\Example\\\\Other';\n",
    );
}

const OTHER_CONTROLLER: &str = r"<?php
namespace Swag\Example\Controller;

use Shopware\Core\Framework\Routing\ApiRouteScope;
use Symfony\Component\HttpFoundation\JsonResponse;
use Symfony\Component\Routing\Attribute\Route;

#[Route(defaults: ['_routeScope' => [ApiRouteScope::ID]])]
class OtherController
{
    #[Route(path: '/api/_action/other', name: 'api.action.other', methods: ['GET'])]
    public function status(): JsonResponse
    {
        return new JsonResponse(['other' => true, 'more' => 1]);
    }
}
";

#[test]
fn one_service_covers_several_controllers() {
    let project = client_project();
    let path = project
        ._root
        .path()
        .join("src/Controller/OtherController.php");
    std::fs::write(&path, OTHER_CONTROLLER).unwrap();
    project
        .php
        .index(&ParsedFile::new(
            path.to_str().unwrap().to_owned(),
            OTHER_CONTROLLER.as_bytes().to_vec(),
        ))
        .unwrap();
    let find = |name: &str| controller_named(&project.php, name).unwrap();
    let controllers = [
        find("Swag\\Example\\Controller\\ClientController"),
        find("Swag\\Example\\Controller\\OtherController"),
    ];
    let other = "@admin-api-client Swag\\Example\\Controller\\OtherController";
    let fixed = |before: &str, title: &str| {
        let (document, _) = check_diagnostics(&*project.inspection, &project.uri, before);
        let after = client_update(&document, &controllers)
            .unwrap()
            .unwrap()
            .source;
        let fix = check_fix(
            &*project.inspection,
            &project.uri,
            before,
            UPDATE_API_CLIENT_FIX_ID,
            &after,
        );
        assert_eq!(fix.title, title);
        check_diagnostics(&*project.inspection, &project.uri, &after);
        after
    };
    let generated = fixed(
        &format!("// {CLIENT_TAG}\n// {other}\n"),
        "Generate from ClientController and OtherController",
    );
    // One class with both tags, and no tag left above it.
    assert!(generated.starts_with("const { ApiService }"), "{generated}");
    assert_eq!(generated.matches("@admin-api-client").count(), 2);
    for part in [
        "actions of these controllers.",
        "class ClientApiService",
        "async status(id: string",
        // The second action of that name, with a type of its own.
        "async statusGet(",
        "Promise<StatusGetResponse>",
    ] {
        assert!(generated.contains(part), "{part}\n{generated}");
    }

    // A second controller is added to a service, and removed from it.
    let one = client_update(
        &check_diagnostics(
            &*project.inspection,
            &project.uri,
            &format!("// {CLIENT_TAG}\n"),
        )
        .0,
        &controllers[..1],
    )
    .unwrap()
    .unwrap()
    .source;
    let line = " * @admin-api-client Swag\\Example\\Controller\\ClientController\n";
    let title = "Update from ClientController and OtherController";
    let both = fixed(
        &outdated(&one.replace(line, &format!("{line} * {other}\n"))),
        title,
    );
    assert_eq!(
        both,
        generated.replace(
            "actions of these controllers",
            "actions of ClientController"
        )
    );
    let (document, problems) = check_diagnostics(
        &*project.inspection,
        &project.uri,
        &outdated(&both.replace(&format!(" * {other}\n"), "")),
    );
    assert_eq!(
        problems[0].message,
        "The service does not match ClientController: statusGet() has no action"
    );
    assert_eq!(
        client_update(&document, &controllers[..1])
            .unwrap()
            .unwrap()
            .source,
        one
    );
}
