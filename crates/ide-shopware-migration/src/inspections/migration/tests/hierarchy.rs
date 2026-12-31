use super::super::ENTITY_SEARCH_RESULT_GET_ENTITIES_FIX_ID;
use super::*;

const URI: &str = "file:///project/src/Loader.php";

/// Shopware 6.7 announcing that EntitySearchResult stops being a collection.
fn hierarchy_index() -> TestIndex {
    let index = migration_inspection_php_index();
    index.add(
        "/project/vendor/Spl.php",
        "<?php interface Traversable {} interface IteratorAggregate extends Traversable {}",
    );
    index.add(
        "/project/vendor/Dal.php",
        r"<?php
namespace Shopware\Core\Framework\Struct;
abstract class Struct implements \JsonSerializable {}
abstract class Collection extends Struct implements \IteratorAggregate, \Countable {}

namespace Shopware\Core\Framework\DataAbstractionLayer;
class EntityCollection extends \Shopware\Core\Framework\Struct\Collection {}

namespace Shopware\Core\Framework\DataAbstractionLayer\Search;
use Shopware\Core\Framework\DataAbstractionLayer\EntityCollection;
use Shopware\Core\Framework\Deprecation\BCChange\ClassHierarchyChange;
use Shopware\Core\Framework\Struct\Struct;

#[ClassHierarchyChange(version: 'v6.8.0', description: 'Will no longer extend EntityCollection.', newParentClass: Struct::class)]
class EntitySearchResult extends EntityCollection implements \JsonSerializable
{
    public function getEntities(): EntityCollection {}
}

class ListingResult extends EntitySearchResult {}

interface Legacy {}

#[ClassHierarchyChange(version: 'v6.8.0', description: 'Will no longer implement Legacy.')]
class Prose implements Legacy {}

class OldParent {}

#[ClassHierarchyChange(version: 'v6.9.0', description: 'Moves.', newParentClass: Struct::class)]
class Moved extends OldParent {}
",
    );
    index
}

fn source(body: &str) -> String {
    r"<?php
namespace Acme;

use Shopware\Core\Framework\DataAbstractionLayer\EntityCollection;
use Shopware\Core\Framework\DataAbstractionLayer\Search\{EntitySearchResult, ListingResult, Legacy, Prose, Moved, OldParent};
use Shopware\Core\Framework\Struct\Struct;

class Loader
{
    private ?EntityCollection $typed = null;

    /** @var EntityCollection|null */
    private $untyped;

    public function __construct(?EntityCollection $entities = null) {}

    private function clean(EntityCollection|array $result, int $limit = 0): void {}

    private function each(iterable $items): void {}

    private function result(EntityCollection|EntitySearchResult $result): void {}

    private function struct(Struct $struct): void {}

    private function any(mixed $value, object $object, \JsonSerializable $json): void {}

    /** @param EntityCollection $documented */
    private function documented($documented): void {}

    private function legacy(Legacy $legacy): void {}

    private function old(OldParent $old): void {}

BODY
}
"
    .replace("BODY", body)
}

#[test]
fn search_results_used_as_collections_are_reported_and_fixed() {
    let index = hierarchy_index();
    let inspection = migration(&index, 7);
    let method = |signature: &str, body: &str| {
        source(&format!("    public function run({signature} {{ {body} }}"))
    };
    for (signature, before, after) in [
        (
            "EntitySearchResult $r): void",
            "$this->clean({|shopware.migration.announced.hierarchy:$r|}, 5);",
            "$this->clean($r->getEntities(), 5);",
        ),
        (
            "ListingResult $r): void",
            "$this->clean(limit: 5, result: {|shopware.migration.announced.hierarchy:$r|});",
            "$this->clean(limit: 5, result: $r->getEntities());",
        ),
        (
            "EntitySearchResult $r): void",
            "$this->each({|shopware.migration.announced.hierarchy:$r|});",
            "$this->each($r->getEntities());",
        ),
        (
            "?EntitySearchResult $r): void",
            "new self({|shopware.migration.announced.hierarchy:$r|});",
            "new self($r?->getEntities());",
        ),
        (
            "EntitySearchResult $r): EntityCollection",
            "return {|shopware.migration.announced.hierarchy:$r|};",
            "return $r->getEntities();",
        ),
        (
            "EntitySearchResult $r): void",
            "$this->typed = {|shopware.migration.announced.hierarchy:$r|};",
            "$this->typed = $r->getEntities();",
        ),
    ] {
        check_only_migration_fix(
            &inspection,
            URI,
            &method(signature, before),
            ENTITY_SEARCH_RESULT_GET_ENTITIES_FIX_ID,
            &method(signature, after),
        );
    }
}

#[test]
fn values_that_still_fit_after_the_hierarchy_change_are_left_alone() {
    let index = hierarchy_index();
    let (document, problems) = check_diagnostics(
        migration(&index, 7).as_ref(),
        URI,
        &source(
            r"
    public function run(EntitySearchResult $r, EntityCollection $c, Prose $prose): EntitySearchResult
    {
        $this->clean($r->getEntities());
        $this->clean($c);
        $this->clean([]);
        $this->result($r);
        $this->struct($r);
        $this->any($r, $r, $r);
        $this->documented($r);
        $this->legacy($prose);
        $this->untyped = $r;
        count($r);
        $closure = function () use ($r) { return $r; };

        return $r;
    }

    /** @return EntityCollection */
    public function undeclared(EntitySearchResult $r) { return $r; }

    /** @deprecated tag:v6.8.0 */
    public function removed(EntitySearchResult $r): EntityCollection { return $r; }",
        ),
    );
    assert!(document.parse_errors().is_empty());
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn values_without_a_safe_replacement_have_no_fix() {
    let index = hierarchy_index();
    let (_, problems) = check_diagnostics(
        migration(&index, 7).as_ref(),
        URI,
        &source(
            r"
    public function run(EntitySearchResult $r, bool $maybe, Moved $moved): void
    {
        $value = $maybe ? $r : [];
        $this->clean({|shopware.migration.announced.hierarchy:$value|});
        $this->old({|shopware.migration.announced.hierarchy:$moved|});
    }",
        ),
    );
    assert!(problems.iter().all(|problem| problem.fixes.is_empty()));
    assert_eq!(
        problems
            .iter()
            .map(|problem| problem.message.as_str())
            .collect::<Vec<_>>(),
        [
            r"Shopware 6.8: Shopware\Core\Framework\DataAbstractionLayer\Search\EntitySearchResult changes its parent class to Shopware\Core\Framework\Struct\Struct; Shopware\Core\Framework\DataAbstractionLayer\EntityCollection|array is expected here, use getEntities()",
            r"Shopware 6.9: Shopware\Core\Framework\DataAbstractionLayer\Search\Moved changes its parent class to Shopware\Core\Framework\Struct\Struct; Shopware\Core\Framework\DataAbstractionLayer\Search\OldParent is expected here",
        ]
    );
}
