use super::*;
use swlsp_lsp_protocol::DiagnosticSeverity;

const URI: &str = "file:///project/custom/plugins/Acme/src/Reader.php";

fn index() -> TestIndex {
    let index = migration_inspection_php_index();
    index.add(
        "/project/vendor/Announced.php",
        r#"<?php
namespace Shopware\Core\Framework;

use Shopware\Core\Framework\Deprecation\BCChange\ExceptionChange;
use Shopware\Core\Framework\Deprecation\BCChange\ExperimentalReplacement;

class DomainException extends \RuntimeException {}
class NewException extends DomainException {}
class OldException extends \RuntimeException {}
class TableNotFoundException extends \RuntimeException {}
class NewGenerator {}

class Tables
{
    #[ExceptionChange(version: 'v6.8.0', newExceptions: [], description: 'Will no longer throw TableNotFoundException for a missing table but return false.')]
    public function columnExists(string $table): bool { return true; }

    /**
     * @throws OldException
     */
    #[ExceptionChange(version: 'v6.8.0', newExceptions: [NewException::class])]
    public function decode(): void {}
}

#[ExperimentalReplacement(version: 'v6.9.0', feature: 'REWORK', replacement: NewGenerator::class)]
class Generator { public static function create(): self { return new self(); } }

#[ExperimentalReplacement(version: 'v6.9.0', feature: 'REWORK', description: 'Handled internally.')]
class Merger {}
"#,
    );
    index
}

fn check(fixture: &str) -> Vec<String> {
    let index = index();
    let (document, problems) = check_diagnostics(migration(&index, 7).as_ref(), URI, fixture);
    assert!(document.parse_errors().is_empty());
    problems
        .iter()
        .map(|problem| {
            let experimental = problem.id.as_str().ends_with(".experimental");
            assert_eq!(
                problem.severity,
                Some(if experimental {
                    DiagnosticSeverity::HINT
                } else {
                    DiagnosticSeverity::WARNING
                })
            );
            problem.message.clone()
        })
        .collect()
}

fn source(body: &str) -> String {
    format!(
        r"<?php
namespace Acme;

use Shopware\Core\Framework\{{DomainException, NewException, OldException, TableNotFoundException, Tables}};

class Reader
{{
    public function read(Tables $tables): void
    {{
        {body}
    }}
}}
"
    )
}

#[test]
fn catches_of_exceptions_that_go_away_are_reported() {
    assert_eq!(
        check(&source(
            "try { if ($tables->columnExists('a') && $tables->columnExists('b')) { return; } } catch ({|shopware.migration.announced.exception:TableNotFoundException|}) {}"
        )),
        [
            "Shopware 6.8: Shopware\\Core\\Framework\\Tables::columnExists() no longer throws TableNotFoundException. Will no longer throw TableNotFoundException for a missing table but return false."
        ]
    );
    assert_eq!(
        check(&source(
            "try { try { $tables->decode(); } catch (\\LogicException) {} } catch (\\TypeError | {|shopware.migration.announced.exception:OldException|} $e) {}"
        )),
        [
            "Shopware 6.8: Shopware\\Core\\Framework\\Tables::decode() throws Shopware\\Core\\Framework\\NewException instead of OldException; catch it as well"
        ]
    );
}

#[test]
fn catches_that_work_before_and_after_the_change_are_left_alone() {
    for body in [
        "try { $tables->decode(); } catch (OldException | NewException) {}",
        "try { $tables->decode(); } catch (OldException) {} catch (DomainException) {}",
        "try { $tables->decode(); } catch (OldException) {} catch (\\Throwable) {}",
        "try { $tables->decode(); } catch (\\RuntimeException) {}",
        "try { $tables->columnExists('a'); } catch (OldException) {}",
        "try { return; } catch (OldException) { $tables->decode(); }",
        "try { $run = function () use ($tables) { $tables->decode(); }; } catch (OldException) {}",
        "$tables->decode();",
    ] {
        assert!(check(&source(body)).is_empty());
    }
}

#[test]
fn classes_with_an_experimental_successor_are_a_hint_once_per_file() {
    assert_eq!(
        check(
            r"<?php
namespace Acme;

use {|shopware.migration.announced.experimental:Shopware\Core\Framework\Generator|};

class Reader extends Generator
{
    public function read(Generator $generator, {|shopware.migration.announced.experimental:\Shopware\Core\Framework\Merger|} $merger): void
    {
        Generator::create();
        new \Shopware\Core\Framework\Merger();
    }
}
"
        ),
        [
            "Shopware 6.9: Generator is to be replaced by Shopware\\Core\\Framework\\NewGenerator, which is still experimental (feature flag REWORK). Nothing has to change yet",
            "Shopware 6.9: Merger is to be replaced by a new feature, which is still experimental (feature flag REWORK). Nothing has to change yet. Handled internally."
        ]
    );
}
