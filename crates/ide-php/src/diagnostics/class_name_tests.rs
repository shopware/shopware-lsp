use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp::{Inspection, Problem, TextDocument};
use swlsp_php::PhpIndex;

use super::super::semantic_inspection;
use super::*;
use crate::inspections::test_support::{
    check_diagnostics, check_fix, fix_context, quick_fix_with_id,
};

const URI: &str = "file:///project/src/Consumer.php";

const CLASSES: &str = r"<?php
namespace App\Entity { class ProductEntity {} class OrderEntity {} class Tag {} }
namespace App\Service { class ProductLoader {} class PriceV1 {} class Context {} }
namespace Other { class Context {} class CustomerRepository {} }
namespace Third { class CustomerRepository {} }
";

struct Project {
    index: PhpIndex,
    inspection: Arc<dyn Inspection>,
    _cache: tempfile::TempDir,
}

impl Project {
    fn new() -> Self {
        let cache = tempfile::tempdir().unwrap();
        let index = PhpIndex::open(cache.path(), None).unwrap();
        index
            .index(&ParsedFile::new(
                "/project/src/classes.php",
                CLASSES.as_bytes().to_vec(),
            ))
            .unwrap();
        let features = Arc::new(PhpFeatures::new(Some(index.clone())));
        Self {
            index,
            inspection: semantic_inspection(features),
            _cache: cache,
        }
    }

    fn problems(&self, fixture: &str) -> (Arc<TextDocument>, Vec<Problem>) {
        check_diagnostics(self.inspection.as_ref(), URI, fixture)
    }

    /// Checks the message, the title and the fix of the first marked problem.
    fn corrects(&self, before: &str, label: &str, after: &str) {
        let (_, problems) = self.problems(before);
        assert!(
            problems[0]
                .message
                .ends_with(&format!(". Did you mean '{label}'?")),
            "{}",
            problems[0].message
        );
        let (first, rest) = before.split_once("|}").unwrap();
        let rest = rest.replace("{|php.undefined:", "").replace("|}", "");
        let presentation = check_fix(
            self.inspection.as_ref(),
            URI,
            &format!("{first}|}}{rest}"),
            CORRECT_CLASS_FIX_ID,
            after,
        );
        assert_eq!(presentation.title, format!("Replace with '{label}'"));
    }

    fn suggests_nothing(&self, fixture: &str, message: &str) {
        let (_, problems) = self.problems(fixture);
        assert_eq!(problems[0].message, message);
        assert!(problems[0].fixes.is_empty());
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = self.index.close();
    }
}

#[test]
fn bare_names_are_compared_with_what_the_file_sees_first() {
    let project = Project::new();
    // Imported, under its own name or an alias.
    project.corrects(
        r"<?php
namespace App;
use Other\Context;
new {|php.undefined:Contxet|}();",
        "Context",
        r"<?php
namespace App;
use Other\Context;
new Context();",
    );
    project.corrects(
        r"<?php
namespace App;
use App\Entity\ProductEntity as Product;
function f({|php.undefined:Prodcut|} $p): void {}",
        r"App\Entity\ProductEntity",
        r"<?php
namespace App;
use App\Entity\ProductEntity as Product;
function f(Product $p): void {}",
    );
    // In the same namespace.
    project.corrects(
        r"<?php
namespace App\Service;
new {|php.undefined:ProductLaoder|}();",
        "ProductLoader",
        r"<?php
namespace App\Service;
new ProductLoader();",
    );
}

#[test]
fn a_class_of_another_namespace_is_imported() {
    let project = Project::new();
    project.corrects(
        r"<?php
namespace App;
new {|php.undefined:ProductEnitty|}();",
        r"App\Entity\ProductEntity",
        r"<?php
namespace App;

use App\Entity\ProductEntity;
new ProductEntity();",
    );
    // Several namespaces: the import could land in the wrong one.
    project.corrects(
        r"<?php
namespace A { new {|php.undefined:ProductEnitty|}(); }
namespace B { }",
        r"App\Entity\ProductEntity",
        r"<?php
namespace A { new \App\Entity\ProductEntity(); }
namespace B { }",
    );
}

#[test]
fn qualified_names_keep_the_way_they_are_written() {
    let project = Project::new();
    for (written, corrected) in [
        (r"\App\Entity\ProductEntiy", r"\App\Entity\ProductEntity"),
        (r"\App\Entitty\ProductEntity", r"\App\Entity\ProductEntity"),
        (r"Entity\ProductEntiy", r"Entity\ProductEntity"),
        (r"E\ProductEntiy", r"E\ProductEntity"),
    ] {
        let source =
            |name: &str| format!("<?php\nnamespace App;\nuse App\\Entity as E;\nnew {name}();");
        project.corrects(
            &source(&format!("{{|php.undefined:{written}|}}")),
            r"App\Entity\ProductEntity",
            &source(corrected),
        );
    }
}

#[test]
fn a_misspelled_import_is_corrected_with_its_uses() {
    let project = Project::new();
    project.corrects(
        r"<?php
namespace App;
use App\Entity\ProductEntiy;
/** @param ProductEntiy[] $all */
function f({|php.undefined:ProductEntiy|} $p, array $all): void { new {|php.undefined:ProductEntiy|}(); }",
        r"App\Entity\ProductEntity",
        r"<?php
namespace App;
use App\Entity\ProductEntity;
/** @param ProductEntity[] $all */
function f(ProductEntity $p, array $all): void { new ProductEntity(); }",
    );
    // A namespace, an alias and a group.
    project.corrects(
        r"<?php
use App\Entiy\OrderEntity;
new {|php.undefined:OrderEntity|}();",
        r"App\Entity\OrderEntity",
        r"<?php
use App\Entity\OrderEntity;
new OrderEntity();",
    );
    project.corrects(
        r"<?php
use App\Entity\OrderEntiy as Order;
new {|php.undefined:Order|}();",
        r"App\Entity\OrderEntity",
        r"<?php
use App\Entity\OrderEntity as Order;
new Order();",
    );
    project.corrects(
        r"<?php
use App\Entity\{OrderEntiy, Tag};
new {|php.undefined:OrderEntiy|}(); new Tag();",
        r"App\Entity\OrderEntity",
        r"<?php
use App\Entity\{OrderEntity, Tag};
new OrderEntity(); new Tag();",
    );
}

#[test]
fn a_misspelled_import_stays_when_the_corrected_name_is_taken() {
    let project = Project::new();
    project.corrects(
        r"<?php
use App\Entity\OrderEntity;
use App\Entity\OrderEntiy;
new {|php.undefined:OrderEntiy|}(); new OrderEntity();",
        r"App\Entity\OrderEntity",
        r"<?php
use App\Entity\OrderEntity;
use App\Entity\OrderEntiy;
new OrderEntity(); new OrderEntity();",
    );
}

#[test]
fn uncertain_matches_suggest_nothing() {
    let project = Project::new();
    for name in [
        // Nothing close, and short names are too close to each other.
        "Missing",
        "Tga",
        // The name is right, the import is missing.
        "OrderEntity",
        // Two classes have the closest name.
        "CustomerRepositry",
        // Another version is another class.
        "PriceV2",
    ] {
        project.suggests_nothing(
            &format!("<?php\nnamespace App;\nnew {{|php.undefined:{name}|}}();"),
            &format!("Undefined class {name}"),
        );
    }
    // Both the namespace and the name differ.
    project.suggests_nothing(
        r"<?php new {|php.undefined:\App\Entitty\ProductEntiy|}();",
        r"Undefined class \App\Entitty\ProductEntiy",
    );
}

#[test]
fn a_changed_document_rejects_the_correction() {
    let project = Project::new();
    let (document, problems) =
        project.problems(r"<?php new {|php.undefined:\App\Entity\ProductEntiy|}();");
    let mut context = fix_context(&document, &problems[0], &problems[0].fixes[0], None);
    context.document = Arc::new(TextDocument::new(URI, document.source(), 2));
    let fix = quick_fix_with_id(project.inspection.as_ref(), CORRECT_CLASS_FIX_ID);
    let error = fix
        .as_rewrite()
        .unwrap()
        .build(&Context::background(), &context)
        .unwrap_err();
    assert!(
        error
            .downcast_ref::<HandleError>()
            .is_some_and(HandleError::is_stale)
    );
}
