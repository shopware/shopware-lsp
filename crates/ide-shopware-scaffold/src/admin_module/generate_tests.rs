//! Description and modules written in one step.

use std::sync::Arc;

use swlsp_ide::codeaction::testing::GenerationTestHost;
use swlsp_lsp::Context;
use swlsp_uriutil::file_uri;

use super::super::tests::Plugin;
use super::{AdminModuleGenerateProvider, AdminModuleGenerateRequest, Planned};

const DESCRIPTION: &str = "src/Resources/shopware-lsp/admin-modules.yaml";
const ADMIN: &str = "src/Resources/app/administration/src";

fn plugin() -> Plugin {
    let plugin = Plugin::new();
    plugin.write(
        "composer.json",
        r#"{"name": "acme/review", "type": "shopware-platform-plugin",
            "autoload": {"psr-4": {"Acme\\Review\\": "src/"}},
            "extra": {"shopware-plugin-class": "Acme\\Review\\AcmeReview"}}"#,
    );
    plugin
}

fn plan(plugin: &Plugin, directory: &str, entities: &[&str]) -> Result<Planned, String> {
    AdminModuleGenerateProvider::new(
        plugin.path(""),
        plugin.generator.clone(),
        Arc::new(GenerationTestHost::default()),
    )
    .plan(
        &Context::background(),
        &AdminModuleGenerateRequest {
            directory_uri: file_uri(&plugin.path(directory)),
            entities: entities.iter().map(|entity| (*entity).to_owned()).collect(),
        },
    )
    .map_err(|error| error.to_string())
}

#[test]
fn an_entity_gets_its_description_and_its_module_in_one_edit() {
    let plugin = plugin();
    let planned = plan(&plugin, "", &["acme_review"]).unwrap();
    assert_eq!(planned.modules, ["acme-review"]);
    let (created, updated, deleted) = plugin.apply(&planned.plan);
    assert_eq!(created[0], DESCRIPTION);
    assert!(created.contains(&format!("{ADMIN}/main.js")));
    assert!(created.contains(&format!(
        "{ADMIN}/module/acme-review/generated/page/acme-review-list/index.js"
    )));
    assert!(updated.is_empty() && deleted.is_empty());
    assert_eq!(
        plugin.read(DESCRIPTION),
        "modules:\n  acme-review:\n    entity: acme_review\n"
    );

    // Again, from any directory of the plugin: nothing left to do.
    for entities in [&["acme_review"][..], &[]] {
        let planned = plan(&plugin, "src/Core", entities).unwrap();
        assert_eq!(plugin.apply(&planned.plan), Default::default());
        assert_eq!(planned.modules, ["acme-review"]);
    }
}

#[test]
fn an_edited_description_is_generated_without_naming_entities() {
    let plugin = plugin();
    plugin.apply(&plan(&plugin, "", &["acme_review"]).unwrap().plan);
    plugin.write(
        DESCRIPTION,
        "modules:\n  acme-review:\n    entity: acme_review\n    icon: regular-star\n",
    );
    let (created, updated, _) = plugin.apply(&plan(&plugin, "", &[]).unwrap().plan);
    assert!(created.is_empty());
    assert_eq!(
        updated,
        [format!("{ADMIN}/module/acme-review/generated/index.js")]
    );
}

#[test]
fn errors_say_what_would_work() {
    let plugin = plugin();
    for (entities, expected) in [
        (
            &["acme_reviews"][..],
            "Entity \"acme_reviews\" is not defined",
        ),
        (&["review"], "needs a vendor prefix"),
        (&[], "describes no Administration module"),
    ] {
        let error = plan(&plugin, "", entities).err().unwrap();
        assert!(error.contains(expected), "{error}");
        assert!(error.contains("the plugin defines acme_review"), "{error}");
    }
    plugin.write(DESCRIPTION, "modules: [\n");
    let error = plan(&plugin, "", &["acme_review"]).err().unwrap();
    assert!(error.contains("admin-modules.yaml"), "{error}");
}
