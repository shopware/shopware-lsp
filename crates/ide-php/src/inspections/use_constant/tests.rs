use std::sync::Arc;

use swlsp_lsp::Inspection;
use swlsp_php::PhpIndex;
use swlsp_store::{Indexer, ParsedFile};

use super::new_use_constant;
use crate::inspections::test_support::{check_diagnostics, check_only_fix};

const URI: &str = "file:///project/src/Live.php";

const HTTP: &str = r"<?php
namespace Symfony\Component\HttpFoundation;
class Response {
    public const HTTP_OK = 200;
    public const HTTP_MOVED_PERMANENTLY = 301;
    public const HTTP_FOUND = 302;
    public const HTTP_NOT_FOUND = 404;
    public const OTHER = 999;
    public function getStatusCode(): int { return $this->statusCode; }
}
class JsonResponse extends Response {}
class Request {
    public const METHOD_POST = 'POST';
    public function getMethod(): string { return $this->method; }
}
";

const PSR: &str = r"<?php
namespace Psr\Http\Message;
interface ResponseInterface { public function getStatusCode(): int; }
";

const JOB: &str = r"<?php
namespace App;
class Job {
    public const STATUS_OPEN = 'open';
    public const STATUS_DONE = 'done';
    /** @deprecated */
    public const STATUS_OLD = 'old';
    private const STATUS_HIDDEN = 'hidden';
    public const KIND_A = 'same';
    public const KIND_B = 'same';
    public const NAME = 'job';
    public const LEVEL = 3;

    /** @return self::STATUS_*|null */
    public function status(): ?string { return $this->status; }
    /** @return self::KIND_* */
    public function kind(): string { return $this->kind; }
    /** @return list<self::STATUS_*> */
    public function all(): array { return []; }
    /** @phpstan-return Job::LEVEL */
    public static function level(): int { return self::LEVEL; }
    public function name(): string { return self::NAME; }
    public function plain(): string { return $this->plain; }
    public function mode() { return $this->mode; }
}
class SpecialJob extends Job {
    public function status(): ?string { return parent::status(); }
}
";

const META: &str = r"<?php
namespace PHPSTORM_META {
    expectedReturnValues(\App\Job::mode(), \App\Job::STATUS_OPEN, \App\Job::STATUS_DONE);
}
";

fn inspection() -> (tempfile::TempDir, Arc<dyn Inspection>) {
    std::hint::black_box(swlsp_parser_php::parse as fn(&str) -> _);
    let cache = tempfile::tempdir().unwrap();
    let php = PhpIndex::open(cache.path().join("php"), None).unwrap();
    for (path, source) in [
        ("/project/vendor/http.php", HTTP),
        ("/project/vendor/psr.php", PSR),
        ("/project/src/Job.php", JOB),
        ("/project/.phpstorm.meta.php", META),
    ] {
        php.index(&ParsedFile::new(path, source.as_bytes().to_vec()))
            .unwrap();
    }
    (cache, new_use_constant(Some(php)))
}

#[test]
fn reports_literals_compared_with_known_framework_values() {
    let (_cache, inspection) = inspection();
    check_diagnostics(
        inspection.as_ref(),
        URI,
        r"<?php
namespace Demo;
use Psr\Http\Message\ResponseInterface;
use Symfony\Component\HttpFoundation\{JsonResponse, Request, Response};

function run(Response $response, ?JsonResponse $json, ResponseInterface $psr, Request $request): void {
    $response->getStatusCode() === {|php.useConstant:200|};
    {|php.useConstant:404|} !== $json?->getStatusCode();
    ($psr->getStatusCode()) == ({|php.useConstant:200|});
    $request->getMethod() != {|php.useConstant:'POST'|};
    match ($response->getStatusCode()) { {|php.useConstant:200|}, {|php.useConstant:404|} => 200, default => 404 };
    switch ($request->getMethod()) { case {|php.useConstant:'POST'|}: return; default: 'POST'; }
    \in_array($response->getStatusCode(), [{|php.useConstant:301|}, {|php.useConstant:302|}], true);

    $response->getStatusCode() === Response::HTTP_OK;
    $response->getStatusCode() === 999;
    $response->getStatusCode() === '200';
    $response->getStatusCode() >= 404;
    $response->getStatusCode() + 200;
    $request->getMethod() === 'post';
    $unknown->getStatusCode() === 200;
}
",
    );
}

#[test]
fn reads_constants_from_phpdoc_metadata_and_return_statements() {
    let (_cache, inspection) = inspection();
    check_diagnostics(
        inspection.as_ref(),
        URI,
        r"<?php
namespace Demo;
use App\{Job, SpecialJob};

function run(Job $job, SpecialJob $special): void {
    $job->status() === {|php.useConstant:'open'|};
    $special->status() === {|php.useConstant:'done'|};
    Job::level() === {|php.useConstant:3|};
    $job->mode() === {|php.useConstant:'done'|};
    $job->name() === {|php.useConstant:'job'|};

    $job->status() === 'old';
    $job->status() === 'hidden';
    $job->status() === 'job';
    $job->kind() === 'same';
    $job->all() === 'open';
    $job->plain() === 'open';
}
",
    );
}

#[test]
fn checks_phpunit_assertions_without_return_statements() {
    let (_cache, inspection) = inspection();
    check_diagnostics(
        inspection.as_ref(),
        URI,
        r"<?php
namespace Demo;
use App\Job;
use PHPUnit\Framework\TestCase;
use Symfony\Component\HttpFoundation\Response;

class LiveTest extends TestCase {
    public function testRun(Response $response, Job $job): void {
        self::assertSame({|php.useConstant:200|}, $response->getStatusCode());
        $this->assertEquals({|php.useConstant:404|}, $response->getStatusCode(), 'message');
        static::assertNotSame(actual: $job->status(), expected: {|php.useConstant:'open'|});
        self::assertSame('job', $job->name());
        self::assertGreaterThan(200, $response->getStatusCode());
    }
}
",
    );
}

#[test]
fn fix_imports_the_class_or_uses_self() {
    let (_cache, inspection) = inspection();
    check_only_fix(
        inspection.as_ref(),
        URI,
        "<?php\nnamespace Demo;\n\nuse Psr\\Http\\Message\\ResponseInterface;\n\nfunction f(ResponseInterface $r): bool { return $r->getStatusCode() === {|php.useConstant:200|}; }\n",
        "<?php\nnamespace Demo;\n\nuse Psr\\Http\\Message\\ResponseInterface;\nuse Symfony\\Component\\HttpFoundation\\Response;\n\nfunction f(ResponseInterface $r): bool { return $r->getStatusCode() === Response::HTTP_OK; }\n",
    );
    // Another class already has the short name.
    check_only_fix(
        inspection.as_ref(),
        URI,
        "<?php\nnamespace Demo;\n\nuse GuzzleHttp\\Psr7\\Response;\nuse Psr\\Http\\Message\\ResponseInterface;\n\nfunction f(ResponseInterface $r): bool { return $r->getStatusCode() === {|php.useConstant:200|}; }\n",
        "<?php\nnamespace Demo;\n\nuse GuzzleHttp\\Psr7\\Response;\nuse Psr\\Http\\Message\\ResponseInterface;\n\nfunction f(ResponseInterface $r): bool { return $r->getStatusCode() === \\Symfony\\Component\\HttpFoundation\\Response::HTTP_OK; }\n",
    );
    // Inside the class the private constant is reachable.
    check_only_fix(
        inspection.as_ref(),
        "file:///project/src/Own.php",
        "<?php\nnamespace App;\nclass Own {\n    private const ON = 'on';\n    /** @return self::ON */\n    private function state(): string { return $this->state; }\n    public function isOn(): bool { return $this->state() === {|php.useConstant:'on'|}; }\n}\n",
        "<?php\nnamespace App;\nclass Own {\n    private const ON = 'on';\n    /** @return self::ON */\n    private function state(): string { return $this->state; }\n    public function isOn(): bool { return $this->state() === self::ON; }\n}\n",
    );
}
