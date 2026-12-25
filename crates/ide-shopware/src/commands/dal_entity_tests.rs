use std::sync::Arc;

use serde_json::{Value, json};
use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{CommandProvider, Context};
use swlsp_shopware_dal::Index;

use super::*;
use crate::dal_criteria::Catalog;

fn definition(class: &str, entity: &str, fields: &str) -> String {
    format!(
        "<?php namespace Acme;
class {class} extends EntityDefinition {{
    public const ENTITY_NAME = '{entity}';
    public function getEntityName(): string {{ return self::ENTITY_NAME; }}
    protected function defineFields(): FieldCollection {{
        return new FieldCollection([
            (new IdField('id', 'id'))->addFlags(new PrimaryKey(), new Required()),
            {fields}
        ]);
    }}
}}"
    )
}

fn call(command: &str, params: Value) -> Result<Value, String> {
    call_in("/project", command, params)
}

fn call_in(root: &str, command: &str, params: Value) -> Result<Value, String> {
    let directory = tempfile::tempdir().unwrap();
    let index = Arc::new(Index::new(directory.path(), None).unwrap());
    let extension = "<?php namespace Acme;
class BookExtension extends EntityExtension {
    public function getEntityName(): string { return 'book'; }
    public function extendFields(FieldCollection $collection): void {
        $collection->add(new OneToManyAssociationField('reviews', ReviewDefinition::class, 'book_id'));
    }
}";
    for (path, source) in [
        (
            "src/BookDefinition.php",
            definition(
                "BookDefinition",
                "book",
                "(new StringField('title', 'title'))->addFlags(new Required()),
            new FkField('author_id', 'authorId', AuthorDefinition::class),
            new ManyToOneAssociationField('author', 'author_id', AuthorDefinition::class),
            new ManyToOneAssociationField('shop', 'shop_id', MissingDefinition::class),",
            ),
        ),
        (
            "src/AuthorDefinition.php",
            definition(
                "AuthorDefinition",
                "author",
                "new OneToManyAssociationField('books', BookDefinition::class, 'author_id'),",
            ),
        ),
        (
            "src/ReviewDefinition.php",
            definition("ReviewDefinition", "book_review", ""),
        ),
        ("src/BookExtension.php", extension.to_owned()),
        (
            "tests/TestExtension.php",
            extension
                .replace("BookExtension", "TestExtension")
                .replace("reviews", "testReviews"),
        ),
        (
            "tests/FakeDefinition.php",
            definition("FakeDefinition", "book_fake", ""),
        ),
        (
            "tests/BookDefinition.php",
            definition("TestBookDefinition", "book", ""),
        ),
    ] {
        index
            .index(&ParsedFile::from_source(format!("{root}/{path}"), source))
            .unwrap();
    }
    let provider = DalEntityCatalogProvider::new(root, Arc::new(Catalog::new(index, None)));
    let ctx = Context::background();
    provider.commands(&ctx)[command](&ctx, Some(&params)).map_err(|error| error.to_string())
}

fn names(items: &Value) -> Vec<&str> {
    items
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect()
}

#[test]
fn lists_entities_without_those_of_tests() {
    let listed = call(LIST_DAL_ENTITIES_COMMAND, json!({"search": "book"})).unwrap();
    assert_eq!(names(&listed["entities"]), ["book", "book_review"]);
    let book = &listed["entities"][0];
    assert_eq!(book["kind"], "entity");
    assert_eq!(book["associations"], 3);
    assert!(
        book["fileUri"]
            .as_str()
            .unwrap()
            .ends_with("/src/BookDefinition.php")
    );
    // Only directories inside the project mark a file as a test.
    let below_tests = call_in("/home/tests/project", LIST_DAL_ENTITIES_COMMAND, json!({})).unwrap();
    assert_eq!(
        names(&below_tests["entities"]),
        ["author", "book", "book_review"]
    );
    let limited = call(LIST_DAL_ENTITIES_COMMAND, json!({"limit": 1})).unwrap();
    assert_eq!(limited["total"], 3);
    assert_eq!(names(&limited["entities"]), ["author"]);
    assert!(call(LIST_DAL_ENTITIES_COMMAND, json!({"limit": -1})).is_err());
}

#[test]
fn describes_fields_associations_and_extensions() {
    let found = call(GET_DAL_ENTITY_COMMAND, json!({"entity": "book"})).unwrap();
    let book = &found["entity"];
    assert_eq!(book["definitionClass"], "Acme\\BookDefinition");
    assert!(book["otherDefinitions"].is_null(), "{book}");
    let fields = book["fields"].as_array().unwrap();
    let field = |name: &str| fields.iter().find(|field| field["name"] == name).unwrap();
    assert_eq!(field("id")["primary"], true);
    assert_eq!(field("title")["requiredOnCreate"], "always");
    assert_eq!(field("authorId")["column"], "author_id");
    assert_eq!(field("authorId")["references"], "author");
    assert!(field("authorId")["requiredOnCreate"].is_null());

    let associations = &book["associations"];
    assert_eq!(names(associations), ["author", "shop", "reviews"]);
    assert_eq!(associations[0]["entity"], "author");
    assert_eq!(associations[0]["toMany"], false);
    assert!(associations[0]["extensionUri"].is_null());
    assert!(associations[1]["entity"].is_null());
    assert_eq!(associations[2]["entity"], "book_review");
    assert_eq!(associations[2]["toMany"], true);
    assert!(
        associations[2]["extensionUri"]
            .as_str()
            .unwrap()
            .ends_with("/src/BookExtension.php")
    );
}

#[test]
fn follows_association_paths_and_explains_wrong_segments() {
    let get = |entity: &str, path: &str| {
        call(
            GET_DAL_ENTITY_COMMAND,
            json!({"entity": entity, "path": path}),
        )
        .unwrap()
    };
    for path in ["books.reviews", "author.books.reviews"] {
        assert_eq!(
            get("author", path)["entity"]["name"],
            "book_review",
            "{path}"
        );
    }
    let typo = get("author", "books.revews");
    assert!(typo["entity"].is_null());
    assert_eq!(
        typo["error"],
        "the entity book has no association \"revews\""
    );
    assert_eq!(typo["similar"][0], "reviews");
    let field = get("book", "title");
    assert_eq!(
        field["error"],
        "book.title is a field (StringField), not an association"
    );
    let missing = get("book", "shop");
    assert!(
        missing["error"].as_str().unwrap().contains("not indexed"),
        "{missing}"
    );
    let unknown = get("bok", "");
    assert_eq!(unknown["error"], "unknown DAL entity \"bok\"");
    assert_eq!(unknown["similar"][0], "book");
    assert_eq!(get("books", "")["similar"][0], "book");
    assert!(get("book", "testReviews")["entity"].is_null());
    assert!(call(GET_DAL_ENTITY_COMMAND, json!({"entity": ""})).is_err());
}
