use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_php::PhpIndex;

use super::contract::{contract_of, delegated_methods};

/// The contract of `Shopware\Core\Target` in `source`, with the methods a
/// decorator hands on.
fn contract(source: &str) -> Option<(String, Vec<String>)> {
    let cache = tempfile::tempdir().unwrap();
    let php = PhpIndex::open(cache.path(), None).unwrap();
    php.index(&ParsedFile::new(
        "/project/src/Target.php".to_owned(),
        format!("<?php namespace Shopware\\Core;\n{source}").into_bytes(),
    ))
    .unwrap();
    let snapshot = php.semantic_snapshot();
    let contract = contract_of(&snapshot, "Shopware\\Core\\Target")?;
    let methods = delegated_methods(&snapshot, &contract.fully_qualified).unwrap();
    Some((
        contract.name.to_string(),
        methods
            .into_iter()
            .map(|method| method.name.to_string())
            .collect(),
    ))
}

fn names(contract: &str, methods: &[&str]) -> Option<(String, Vec<String>)> {
    Some((
        contract.to_owned(),
        methods.iter().map(|name| (*name).to_owned()).collect(),
    ))
}

#[test]
fn the_abstract_class_with_get_decorated_is_the_contract() {
    assert_eq!(
        contract(
            "interface Loads { public function load(): int; }
            abstract class AbstractTarget implements Loads {
                abstract public function save(): void;
                public function helper(): void {}
                abstract public function getDecorated(): AbstractTarget;
            }
            class Target extends AbstractTarget {}"
        ),
        names("AbstractTarget", &["getDecorated", "load", "save"])
    );
    // Some routes declare it protected.
    assert_eq!(
        contract(
            "abstract class AbstractTarget {
                abstract protected function getDecorated(): AbstractTarget;
                abstract public function load(): int;
            }
            class Target extends AbstractTarget {}"
        ),
        names("AbstractTarget", &["getDecorated", "load"])
    );
}

#[test]
fn methods_that_become_abstract_are_handed_on() {
    assert_eq!(
        contract(
            "use Shopware\\Core\\Framework\\Deprecation\\BCChange\\BecomesAbstract;
            abstract class AbstractTarget {
                abstract public function getDecorated(): AbstractTarget;
                abstract public function load(): int;
                #[BecomesAbstract(version: 'v6.8.0')]
                public function loadAll(): int { return $this->load(); }
            }
            class Target extends AbstractTarget {}"
        ),
        names("AbstractTarget", &["getDecorated", "load", "loadAll"])
    );
}

#[test]
fn an_interface_of_the_same_vendor_is_the_contract() {
    assert_eq!(
        contract(
            "interface TargetInterface { public function load(): int; }
            interface Resets { public function reset(): void; }
            class Target implements TargetInterface, Resets, \\Psr\\Log\\LoggerAwareInterface {}"
        ),
        names("TargetInterface", &["load"])
    );
    assert_eq!(
        contract("class Target implements \\Psr\\Log\\LoggerAwareInterface {}"),
        None
    );
}

#[test]
fn a_type_no_decorator_can_implement_is_no_contract() {
    for source in [
        "class Target {}",
        // Without getDecorated() the parent shares code, it is no contract.
        "abstract class Base { abstract public function load(): int; } class Target extends Base {}",
        "abstract class AbstractTarget {
            abstract public function getDecorated(): AbstractTarget;
            abstract protected function load(): int;
        }
        class Target extends AbstractTarget {}",
        "/** @internal */ abstract class AbstractTarget {
            abstract public function getDecorated(): AbstractTarget;
        }
        class Target extends AbstractTarget {}",
    ] {
        assert_eq!(contract(source), None, "{source}");
    }
}
