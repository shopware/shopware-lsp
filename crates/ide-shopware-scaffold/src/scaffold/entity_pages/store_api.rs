//! The Store API routes of an entity: one that lists its records and one
//! that returns a single record.

use std::collections::BTreeSet;

use super::release::Condition;
use super::{Target, fill};
use crate::scaffold::paths;
use crate::scaffold::shopware::{GeneratedFile, generated};

const ABSTRACT_LIST: &str = r"
<?php declare(strict_types=1);

namespace %namespace%;

use Shopware\Core\Framework\DataAbstractionLayer\Search\Criteria;
use Shopware\Core\System\SalesChannel\SalesChannelContext;

abstract class Abstract%Class%ListRoute
{
    abstract public function getDecorated(): Abstract%Class%ListRoute;

    abstract public function load(Criteria $criteria, SalesChannelContext $context): %Class%ListRouteResponse;
}
";

const LIST: &str = r"
<?php declare(strict_types=1);

namespace %namespace%;

use %CollectionClass%;
use %RouteAttribute%;
use Shopware\Core\Framework\DataAbstractionLayer\EntityRepository;
use Shopware\Core\Framework\DataAbstractionLayer\Search\Criteria;%filter_import%
use Shopware\Core\Framework\Plugin\Exception\DecorationPatternException;
use Shopware\Core\System\SalesChannel\SalesChannelContext;
use Symfony\Component\DependencyInjection\Attribute\AsAlias;
use Symfony\Component\HttpKernel\Attribute\AsController;

#[AsAlias(Abstract%Class%ListRoute::class)]
#[AsController]
#[Route(defaults: ['_routeScope' => ['store-api']])]
class %Class%ListRoute extends Abstract%Class%ListRoute
{
    /**
     * @param EntityRepository<%Collection%> $%repository%
     */
    public function __construct(
        private readonly EntityRepository $%repository%,
    ) {
    }

    public function getDecorated(): Abstract%Class%ListRoute
    {
        throw new DecorationPatternException(self::class);
    }

    #[Route(
        path: '/store-api/%route%',
        name: 'store-api.%route%.list',
        defaults: ['_entity' => '%entity_name%'],
        methods: ['GET', 'POST'],
    )]
    public function load(Criteria $criteria, SalesChannelContext $context): %Class%ListRouteResponse
    {%filter%
        return new %Class%ListRouteResponse(
            $this->%repository%->search($criteria, $context->getContext()),
        );
    }
}
";

const LIST_RESPONSE: &str = r"
<?php declare(strict_types=1);

namespace %namespace%;

use %CollectionClass%;
use Shopware\Core\Framework\DataAbstractionLayer\Search\EntitySearchResult;
use Shopware\Core\System\SalesChannel\StoreApiResponse;

/**
 * @extends StoreApiResponse<EntitySearchResult<%Collection%>>
 */
class %Class%ListRouteResponse extends StoreApiResponse
{
    /**
     * @return EntitySearchResult<%Collection%>
     */
    public function getResult(): EntitySearchResult
    {
        return $this->object;
    }
}
";

const ABSTRACT_DETAIL: &str = r"
<?php declare(strict_types=1);

namespace %namespace%;

use Shopware\Core\Framework\DataAbstractionLayer\Search\Criteria;
use Shopware\Core\System\SalesChannel\SalesChannelContext;

abstract class Abstract%Class%DetailRoute
{
    abstract public function getDecorated(): Abstract%Class%DetailRoute;

    abstract public function load(string $%property%Id, Criteria $criteria, SalesChannelContext $context): %Class%DetailRouteResponse;
}
";

const DETAIL: &str = r"
<?php declare(strict_types=1);

namespace %namespace%;

use %CollectionClass%;
use %RouteAttribute%;
use Shopware\Core\Framework\DataAbstractionLayer\EntityRepository;
use Shopware\Core\Framework\DataAbstractionLayer\Exception\EntityNotFoundException;
use Shopware\Core\Framework\DataAbstractionLayer\Search\Criteria;%filter_import%
use Shopware\Core\Framework\Plugin\Exception\DecorationPatternException;
use Shopware\Core\System\SalesChannel\SalesChannelContext;
use Symfony\Component\DependencyInjection\Attribute\AsAlias;
use Symfony\Component\HttpKernel\Attribute\AsController;

#[AsAlias(Abstract%Class%DetailRoute::class)]
#[AsController]
#[Route(defaults: ['_routeScope' => ['store-api']])]
class %Class%DetailRoute extends Abstract%Class%DetailRoute
{
    /**
     * @param EntityRepository<%Collection%> $%repository%
     */
    public function __construct(
        private readonly EntityRepository $%repository%,
    ) {
    }

    public function getDecorated(): Abstract%Class%DetailRoute
    {
        throw new DecorationPatternException(self::class);
    }

    #[Route(
        path: '/store-api/%route%/{%property%Id}',
        name: 'store-api.%route%.detail',
        requirements: ['%property%Id' => '[0-9a-f]{32}'],
        defaults: ['_entity' => '%entity_name%'],
        methods: ['GET', 'POST'],
    )]
    public function load(string $%property%Id, Criteria $criteria, SalesChannelContext $context): %Class%DetailRouteResponse
    {
        $criteria->setIds([$%property%Id]);%filter%
        $%property% = $this->%repository%->search($criteria, $context->getContext())->getEntities()->first();
        if ($%property% === null) {
            throw new EntityNotFoundException('%entity_name%', $%property%Id);
        }

        return new %Class%DetailRouteResponse($%property%);
    }
}
";

const DETAIL_RESPONSE: &str = r"
<?php declare(strict_types=1);

namespace %namespace%;

use %EntityClass%;
use Shopware\Core\System\SalesChannel\StoreApiResponse;

/**
 * @extends StoreApiResponse<%Entity%>
 */
class %Class%DetailRouteResponse extends StoreApiResponse
{
    public function get%Class%(): %Entity%
    {
        return $this->object;
    }
}
";

/// What keeps records from customers that are not meant for them yet: the
/// imports and the statements.
fn filters(target: &Target) -> (String, String) {
    let used: Vec<&Condition> = target
        .conditions
        .iter()
        .chain(target.guarded.iter().flat_map(|(_, conditions)| conditions))
        .collect();
    if used.is_empty() {
        return (String::new(), String::new());
    }
    let mut imports =
        "\nuse Shopware\\Core\\Framework\\DataAbstractionLayer\\Search\\Filter\\EqualsFilter;"
            .to_owned();
    let mut statements = String::new();
    let moments: BTreeSet<&str> = used.iter().filter_map(|used| used.moment()).collect();
    if !moments.is_empty() {
        imports.push_str(
            "
use Shopware\\Core\\Framework\\DataAbstractionLayer\\Search\\Filter\\MultiFilter;
use Shopware\\Core\\Framework\\DataAbstractionLayer\\Search\\Filter\\RangeFilter;
use Shopware\\Core\\Defaults;",
        );
    }
    for moment in moments {
        let format = if moment == "$today" {
            "STORAGE_DATE_FORMAT"
        } else {
            "STORAGE_DATE_TIME_FORMAT"
        };
        statements.push_str(&format!(
            "\n        {moment} = (new \\DateTimeImmutable())->format(Defaults::{format});"
        ));
    }
    for condition in &target.conditions {
        statements.push_str(&condition.filter("$criteria", "        "));
    }
    // A caller of the Store API may ask for the association as well.
    for (association, conditions) in &target.guarded {
        statements.push_str(&format!(
            "\n        if ($criteria->hasAssociation('{association}')) {{"
        ));
        let criteria = format!("$criteria->getAssociation('{association}')");
        for condition in conditions {
            statements.push_str(&condition.filter(&criteria, "            "));
        }
        statements.push_str("\n        }");
    }
    (imports, statements + "\n")
}

/// The files of both routes, the list route first.
pub(super) fn files(target: &Target, route_attribute: &str) -> Vec<GeneratedFile> {
    let mut placeholders = target.placeholders();
    placeholders.insert("RouteAttribute", route_attribute.to_owned());
    let (import, filter) = filters(target);
    placeholders.insert("filter_import", import);
    placeholders.insert("filter", filter);
    let class = target.class();
    [
        (format!("{class}ListRoute"), LIST),
        (format!("Abstract{class}ListRoute"), ABSTRACT_LIST),
        (format!("{class}ListRouteResponse"), LIST_RESPONSE),
        (format!("{class}DetailRoute"), DETAIL),
        (format!("Abstract{class}DetailRoute"), ABSTRACT_DETAIL),
        (format!("{class}DetailRouteResponse"), DETAIL_RESPONSE),
    ]
    .into_iter()
    .map(|(name, template)| {
        generated(
            paths::join(&[&target.directory, "SalesChannel", &format!("{name}.php")]),
            fill(template, &placeholders),
        )
    })
    .collect()
}
