use std::sync::Arc;

use super::common::*;
use crate::hover::SymfonyConfigHoverProvider;
use swlsp_lsp::TextDocument;

#[test]
fn config_option_hover_shows_its_type_default_values_and_description() {
    let cache = tempfile::tempdir().unwrap();
    let index = Arc::new(swlsp_symfonyconfig::Index::new(cache.path(), None).unwrap());
    index_file(
        index.as_ref(),
        "/project/vendor/Configuration.php",
        r"<?php
namespace Acme;
use Symfony\Component\Config\Definition\Builder\TreeBuilder;
class Configuration {
    public function getConfigTreeBuilder(): TreeBuilder {
        $treeBuilder = new TreeBuilder('acme');
        $treeBuilder->getRootNode()->children()
            ->enumNode('mode')->values(['fast', 'slow'])->defaultValue('fast')->isRequired()
                ->info('How it runs.')
                ->setDeprecated('acme/bundle', '2.0', 'Unused.');
        return $treeBuilder;
    }
}",
    );
    let provider = SymfonyConfigHoverProvider::new(index, None);
    let source = "acme:\n    \"mode\": fast\n";
    let at = |needle: &str| {
        let document = TextDocument::new("file:///project/config/acme.yaml", source, 1);
        hover(
            &provider,
            &request_at(document, source.find(needle).unwrap() + 1),
        )
    };
    let result = at("mode").expect("hover");
    assert_eq!(
        result.contents.value,
        "`acme.mode` · enum

**Deprecated:** Since acme/bundle 2.0: Unused.

How it runs.

- Required
- Default: `fast`
- Values: `fast`, `slow`

*Acme\\Configuration*"
    );
    let range = result.range.unwrap();
    assert_eq!((range.start.character, range.end.character), (5, 9));
    assert!(at("fast").is_none(), "a value");

    for (uri, source, shown) in [
        (
            "file:///project/config/acme.php",
            "<?php return ['acme' => ['mode' => 'fast']];",
            true,
        ),
        (
            "file:///project/src/Acme.php",
            "<?php $container->prependExtensionConfig('acme', ['mode' => 'fast']);",
            true,
        ),
        (
            "file:///project/src/Acme.php",
            "<?php return ['acme' => ['mode' => 'fast']];",
            false,
        ),
    ] {
        let document = TextDocument::new(uri, source, 1);
        let request = request_at(document, source.find("mode").unwrap() + 1);
        assert_eq!(hover(&provider, &request).is_some(), shown, "{source}");
    }
}
