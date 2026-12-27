use std::path::PathBuf;
use std::sync::Arc;

use swlsp_ide::codelens::testing::*;
use swlsp_ide::codelens::*;
use swlsp_ide_php_support::definition::test_support::php_index;
use swlsp_store::Indexer;
use swlsp_uriutil::file_uri;

use super::*;

// -- messenger --

#[test]
fn messenger_code_lenses_link_messages_handlers_and_dispatches() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let files: Vec<(PathBuf, &str)> = vec![
        (
            root.join("vendor/MessageBusInterface.php"),
            "<?php\nnamespace Symfony\\Component\\Messenger;\ninterface MessageBusInterface {\n    public function dispatch(object $message, array $stamps = []): object;\n}",
        ),
        (
            root.join("src/Message.php"),
            "<?php\nnamespace App;\nclass Message {}",
        ),
        (
            root.join("src/Handler.php"),
            "<?php\nnamespace App;\nuse Symfony\\Component\\Messenger\\Attribute\\AsMessageHandler;\n#[AsMessageHandler]\nclass Handler {\n    public function __invoke(Message $message): void {}\n}",
        ),
        (
            root.join("src/Publisher.php"),
            "<?php\nnamespace App;\nuse Symfony\\Component\\Messenger\\MessageBusInterface;\nfunction publish(MessageBusInterface $messageBus): void {\n    $messageBus->dispatch(new Message());\n}",
        ),
    ];
    let php = php_index(&root.join(".php"));
    let messenger = Arc::new(swlsp_messenger::Index::new(root.join(".messenger"), None).unwrap());
    messenger.set_php_index(php.clone());
    for (path, source) in &files {
        write(path, source);
        let file = parsed(path, source);
        php.index(&file).unwrap();
        messenger.index(&file).unwrap();
    }
    let provider = MessengerCodeLensProvider::new(Some(messenger), Some(php));
    for (index, title) in [
        (1, "Messenger · 1 handler(s) · 1 dispatch(es)"),
        (2, "Handles Messenger message"),
    ] {
        let (path, source) = &files[index];
        let lenses = lenses_for(&provider, path, source);
        let lens = lenses
            .iter()
            .find(|lens| {
                lens.command
                    .as_ref()
                    .is_some_and(|c| c.title.contains(title))
            })
            .unwrap_or_else(|| panic!("{title}: {:?}", titles(&lenses)));
        let command = lens.command.as_ref().unwrap();
        assert_eq!(command.command, OPEN_REFERENCES_COMMAND);
        assert!(!command.arguments.is_empty());
    }
}

// -- serializer --

#[test]
fn serializer_code_lens_links_class_to_deserialize_uses() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let model_path = root.join("src/Model.php");
    let handler_path = root.join("src/Handler.php");
    let model_source = "<?php\nnamespace App;\nclass Model {}\n";
    let handler_source = "<?php\n$serializer->deserialize($data, 'App\\Model', 'json');\n";
    write(&model_path, model_source);
    write(&handler_path, handler_source);
    let php = php_index(&root.join(".php"));
    let serializer =
        Arc::new(swlsp_serializer::Index::new(root.join(".serializer"), None).unwrap());
    php.index(&parsed(&model_path, model_source)).unwrap();
    serializer
        .index(&parsed(&handler_path, handler_source))
        .unwrap();
    let lenses = lenses_for(
        &SerializerCodeLensProvider::new(Some(serializer), Some(php)),
        &model_path,
        model_source,
    );
    assert_eq!(titles(&lenses), vec!["1 serializer use(s)"]);
    assert_eq!(
        lenses[0].command.as_ref().unwrap().command,
        OPEN_REFERENCES_COMMAND
    );
    // Serializer targets keep the zero-based line.
    assert_eq!(
        targets(&lenses[0]),
        vec![swlsp_uriutil::file_uri_with_fragment(
            &p(&handler_path),
            "1"
        )]
    );
}

// -- validation --

#[test]
fn validation_code_lens_links_constraint_and_validator() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let stub_path = root.join("vendor/Validator.php");
    let constraint_path = root.join("src/UniqueName.php");
    let validator_path = root.join("src/UniqueNameValidator.php");
    let stub_source = "<?php\nnamespace Symfony\\Component\\Validator;\nclass Constraint {}\ninterface ConstraintValidatorInterface {}\n";
    let constraint_source = "<?php\nnamespace App\\Validation;\nclass UniqueName extends \\Symfony\\Component\\Validator\\Constraint {}\n";
    let validator_source = "<?php\nnamespace App\\Validation;\nclass UniqueNameValidator implements \\Symfony\\Component\\Validator\\ConstraintValidatorInterface {}\n";
    let php = php_index(&root.join(".php"));
    for (path, source) in [
        (&stub_path, stub_source),
        (&constraint_path, constraint_source),
        (&validator_path, validator_source),
    ] {
        write(path, source);
        php.index(&parsed(path, source)).unwrap();
    }
    let provider = ValidationCodeLensProvider::new(Some(php), None);
    let constraint = lenses_for(&provider, &constraint_path, constraint_source);
    assert_eq!(titles(&constraint), vec!["Open validator"]);
    assert_eq!(targets(&constraint[0]), vec![target(&validator_path, 3)]);
    let validator = lenses_for(&provider, &validator_path, validator_source);
    assert_eq!(titles(&validator), vec!["Open constraint"]);
    assert_eq!(targets(&validator[0]), vec![target(&constraint_path, 3)]);
}

#[test]
fn validation_code_lens_links_constraint_message_to_translations() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let stub_path = root.join("vendor/Constraint.php");
    let constraint_path = root.join("src/UniqueName.php");
    let translation_path = root.join("translations/validators.en.yaml");
    let stub_source = "<?php\nnamespace Symfony\\Component\\Validator;\nclass Constraint {}\n";
    let constraint_source = "<?php\nnamespace App\\Validation;\nfinal class UniqueName extends \\Symfony\\Component\\Validator\\Constraint\n{\n    public string $message = 'validator.unique_name';\n}\n";
    let translation_source = "validator.unique_name: 'The name is already used.'\n";
    for (path, source) in [
        (&stub_path, stub_source),
        (&constraint_path, constraint_source),
        (&translation_path, translation_source),
    ] {
        write(path, source);
    }
    let cache = root.join(".cache");
    let php = php_index(&cache);
    let translations = Arc::new(swlsp_translation::Index::new(&cache, None).unwrap());
    for (path, source) in [
        (&stub_path, stub_source),
        (&constraint_path, constraint_source),
    ] {
        php.index(&parsed(path, source)).unwrap();
    }
    translations
        .index(&parsed(&translation_path, translation_source))
        .unwrap();
    let lenses = lenses_for(
        &ValidationCodeLensProvider::new(Some(php), Some(translations)),
        &constraint_path,
        constraint_source,
    );
    assert_eq!(titles(&lenses), vec!["Open validator translation"]);
    assert_eq!(lenses[0].range.start.line, 4);
    assert_eq!(targets(&lenses[0]), vec![target(&translation_path, 1)]);
}

// -- vite --

#[test]
fn vite_code_lens_links_entry_target_to_config_and_twig_usages() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = root.path();
    let target_path = root.join("assets/app.js");
    let config_path = root.join("vite.config.js");
    let template_path = root.join("templates/base.html.twig");
    let target_source = "console.log('app');";
    let index = Arc::new(swlsp_asset::Index::new(&p(root), cache.path(), None).unwrap());
    for (path, source) in [
        (&target_path, target_source),
        (
            &config_path,
            "export default defineConfig({\n  build: {rollupOptions: {input: {app: './assets/app.js'}}}\n});",
        ),
        (&template_path, "{{ vite_entry_script_tags('app') }}"),
    ] {
        write(path, source);
        index.index(&parsed(path, source)).unwrap();
    }
    let lenses = lenses_for(
        &ViteCodeLensProvider::new(Some(index)),
        &target_path,
        target_source,
    );
    assert_eq!(titles(&lenses), vec!["Vite entry 'app' · 2 related"]);
    let all = targets(&lenses[0]).join("");
    assert!(all.contains(&file_uri(&p(&config_path))));
    assert!(all.contains(&file_uri(&p(&template_path))));
}
