//! Route guards in standalone plugins without installed Symfony sources.

use swlsp_shopware::ResolvedVersion;

use super::php_semantic::php_index_with;
use crate::diagnostics::shopware::ShopwarePhpSemanticAnalyzer;
use crate::diagnostics::test_support::check_problems;

fn check(source: &str, target: Option<(i64, i64)>) -> Vec<String> {
    let (_dir, index) = php_index_with(&[(
        "/project/vendor/EntityRepository.php",
        r"<?php
namespace Shopware\Core\Framework\DataAbstractionLayer;
class EntityRepository {}",
    )]);
    let mut version = ResolvedVersion::default();
    if let Some((minor, patch)) = target {
        version.known = true;
        version.version.major = 6;
        version.version.minor = minor;
        version.version.patch = patch;
    }
    let rule = ShopwarePhpSemanticAnalyzer::new(Some(index)).with_versions(version);
    let (document, issues) = check_problems(&rule, "file:///project/src/Listener.php", source);
    assert!(document.parse_errors().is_empty());
    issues.into_iter().map(|issue| issue.message).collect()
}

#[test]
fn standalone_listeners_follow_imports_request_and_route_locals() {
    let messages = check(
        r"<?php
namespace Test;
use Symfony\Component\HttpKernel\KernelEvents as Kernel;
use Symfony\Component\HttpKernel\Event\ResponseEvent as Response;
use Symfony\Component\EventDispatcher\Attribute\AsEventListener as Listen;

class Subscriber {
    public static function getSubscribedEvents(): array {
        return [Kernel::REQUEST => [['load', -10]], Response::class => 'send'];
    }
    public function {|shopware.php.listener.route_condition:load|}($e) {
        if (!$e->isMainRequest()) return;
        $request = $e->getRequest();
        $route = (string) $request->attributes->get('_route', '');
        if ('frontend.home.page' !== $route) { return; }
        $this->run();
    }
    public function {|shopware.php.listener.route_condition:send|}($e) {
        if ($e->getRequest()->attributes->get('_route') != 'frontend.detail.page') return;
    }
    #[Listen]
    public function {|shopware.php.listener.route_condition:typed|}(Response $e) {
        $route = $e->getRequest()->attributes->get('_route');
        if ($route !== 'frontend.checkout.cart.page') return;
    }
}
#[Listen]
class Invokable {
    public function {|shopware.php.listener.route_condition:__invoke|}(Response $event) {
        $request = $event->getRequest();
        if ($request->attributes->get('_route') !== 'frontend.navigation.page') return;
    }
}",
        None,
    );
    assert!(messages[0].contains("frontend.home.page.request"));
    assert!(messages[1].contains("frontend.detail.page.response"));
    assert!(messages[2].contains("frontend.checkout.cart.page.response"));
    assert!(messages[3].contains("frontend.navigation.page.response"));
}

#[test]
fn listeners_preserve_global_work_custom_events_and_non_route_guards() {
    check(
        r"<?php
namespace Test;
use Symfony\Component\EventDispatcher\Attribute\AsEventListener;
use Symfony\Component\HttpKernel\Event\RequestEvent;
use Acme\KernelEvents;

class Multi {
    public static function getSubscribedEvents(): array {
        return [KernelEvents::REQUEST => 'otherEvent'];
    }
    public function otherEvent(RequestEvent $e) {
        if ($e->getRequest()->attributes->get('_route') !== 'frontend.test') return;
    }
    #[AsEventListener(event: 'frontend.test.request')]
    public function specific(RequestEvent $e) {
        if ($e->getRequest()->attributes->get('_route') !== 'frontend.test') return;
    }
    #[AsEventListener]
    public function global(RequestEvent $e) {
        $this->recordVisit();
        if ($e->getRequest()->attributes->get('_route') !== 'frontend.test') return;
    }
    #[AsEventListener]
    public function noReturn(RequestEvent $e) {
        if ($e->getRequest()->attributes->get('_route') !== 'frontend.test') { $this->log(); }
    }
    #[AsEventListener]
    public function bothPaths(RequestEvent $e) {
        if ($e->getRequest()->attributes->get('_route') !== 'frontend.test') { return; }
        else { $this->log(); }
    }
    #[AsEventListener]
    public function nested(RequestEvent $e) {
        if ($this->enabled) {
            if ($e->getRequest()->attributes->get('_route') !== 'frontend.test') return;
        }
    }
    #[AsEventListener]
    public function reassigned(RequestEvent $e) {
        $route = $e->getRequest()->attributes->get('_route');
        $route = $this->resolve();
        if ($route !== 'frontend.test') return;
    }
    #[AsEventListener]
    public function otherSource(RequestEvent $e) {
        if ($this->request->attributes->get('_route') !== 'frontend.test') return;
    }
    #[AsEventListener]
    public function fallback(RequestEvent $e) {
        if ($e->getRequest()->attributes->get('_route', 'frontend.test') !== 'frontend.test') return;
    }
    #[AsEventListener]
    public function prefix(RequestEvent $e) {
        if (!str_starts_with($e->getRequest()->attributes->get('_route'), 'frontend.')) return;
    }
}",
        Some((7, 0)),
    );
}

#[test]
fn controller_route_event_requires_6_6_10() {
    let source = r"<?php
use Symfony\Component\HttpKernel\KernelEvents;
use Symfony\Component\EventDispatcher\Attribute\AsEventListener;

#[AsEventListener(event: KernelEvents::CONTROLLER)]
class Listener {
    public function {|shopware.php.listener.route_condition:onKernelController|}($event) {
        if ($event->getRequest()->attributes->get('_route') !== 'frontend.test') { return; }
    }
}";
    let unmarked = source.replace(
        "{|shopware.php.listener.route_condition:onKernelController|}",
        "onKernelController",
    );
    check(&unmarked, None);
    check(&unmarked, Some((6, 9)));
    assert!(check(source, Some((6, 10)))[0].contains("frontend.test.controller"));
}

#[test]
fn argument_listeners_only_report_direct_repository_writes_before_validation() {
    let source = r"<?php
namespace Test;
use Symfony\Component\HttpKernel\KernelEvents;
use Shopware\Core\Framework\DataAbstractionLayer\EntityRepository;
class Subscriber {
    public function __construct(private readonly EntityRepository $customers) {}
    public static function getSubscribedEvents(): array {
        return [KernelEvents::CONTROLLER_ARGUMENTS => [
            ['profile', 0], ['read', 0], ['unrelated', 1], ['deferred', 2]
        ]];
    }
    public function {|shopware.php.listener.route_condition:profile|}($event) {
        $request = $event->getRequest();
        if ($request->attributes->get('_route') !== 'frontend.account.profile.save') return;
        $this->customers->update([], $context);
    }
    public function read($event) {
        if ($event->getRequest()->attributes->get('_route') !== 'frontend.test') return;
        $event->setArguments($event->getArguments());
    }
    public function unrelated($event) {
        if ($event->getRequest()->attributes->get('_route') !== 'frontend.test') return;
        $this->other->update([]);
    }
    public function deferred($event) {
        if ($event->getRequest()->attributes->get('_route') !== 'frontend.test') return;
        $later = fn () => $this->customers->update([], $context);
    }
}";
    for version in [None, Some((4, 20)), Some((5, 0)), Some((7, 0))] {
        let messages = check(source, version);
        assert!(!messages[0].contains(".controller_arguments"));
        assert_eq!(
            messages[0].contains("CustomerEvents::MAPPING_CUSTOMER_PROFILE_SAVE"),
            version.is_some_and(|(minor, _)| minor >= 5)
        );
    }
    let generic = source.replace("frontend.account.profile.save", "frontend.other.save");
    assert!(check(&generic, Some((7, 0)))[0].contains("domain event"));
}
