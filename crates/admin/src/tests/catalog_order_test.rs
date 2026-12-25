//! Catalog order must not depend on how one file's rows were collected.

use super::support::*;

const NAMES: [&str; 8] = [
    "golf", "alpha", "hotel", "charlie", "echo", "bravo", "foxtrot", "delta",
];

#[test]
fn registrations_of_one_file_have_a_stable_order() {
    let directory = temp_dir();
    let index = new_indexer(&directory.path().join("cache"));
    let path = path_string(
        directory.path(),
        "src/Administration/Resources/app/administration/src/registry.js",
    );
    let source: String = NAMES
        .iter()
        .map(|name| {
            format!(
                "Shopware.Module.register('sw-{name}', {{ routes: {{ index: {{ component: 'sw-{name}-list', path: 'index' }} }} }});
Shopware.Mixin.register('{name}', {{ methods: {{}} }});
Shopware.Component.register('sw-{name}-list', {{ template: '' }});
"
            )
        })
        .collect();
    index_source(&index, &path, &source);

    let mut expected = NAMES;
    expected.sort_unstable();
    let named = |format: fn(&str) -> String| expected.map(format).to_vec();

    let routes = index.get_all_module_routes().unwrap();
    let routes: Vec<_> = routes.into_iter().map(|route| route.name).collect();
    assert_eq!(routes, named(|name| format!("sw.{name}.index")));
    let mixins = index.get_all_mixins().unwrap();
    let mixins: Vec<_> = mixins.into_iter().map(|mixin| mixin.name).collect();
    assert_eq!(mixins, named(str::to_owned));
    let components = index.get_all_components().unwrap();
    let components: Vec<_> = components
        .into_iter()
        .map(|component| component.name)
        .collect();
    assert_eq!(components, named(|name| format!("sw-{name}-list")));
}
