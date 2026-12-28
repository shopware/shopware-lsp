use swlsp_lsp::{Inspection, Problem};
use swlsp_lsp_phpsemantic::IMPORT_CLASS_FIX_ID;
use swlsp_php::PhpIndex;
use swlsp_store::{Indexer, ParsedFile};

use super::super::semantic_inspection;
use super::*;
use crate::inspections::test_support::{
    check_diagnostics, check_fix, fix_context, quick_fix_with_id,
};

const URI: &str = "file:///project/src/Consumer.php";

const CLASSES: &str = r"<?php
namespace { class GlobalThing {} }
namespace App\Entity { class OrderEntity {} trait Loads {} }
namespace Other { class Context {} class Loads {} }
namespace App\Api { class Context {} }
namespace App\Old { /** @deprecated */ class Context {} }
";

struct Project {
    index: PhpIndex,
    inspection: Arc<dyn Inspection>,
    _cache: tempfile::TempDir,
}

impl Project {
    fn new(classes: &str) -> Self {
        let cache = tempfile::tempdir().unwrap();
        let index = PhpIndex::open(cache.path(), None).unwrap();
        index
            .index(&ParsedFile::new(
                "/project/src/classes.php",
                classes.as_bytes().to_vec(),
            ))
            .unwrap();
        let features = Arc::new(PhpFeatures::new(Some(index.clone())));
        Self {
            index,
            inspection: semantic_inspection(features),
            _cache: cache,
        }
    }

    fn problem(&self, fixture: &str) -> Problem {
        check_diagnostics(self.inspection.as_ref(), URI, fixture)
            .1
            .remove(0)
    }

    fn titles(&self, fixture: &str) -> Vec<String> {
        let (document, problems) = check_diagnostics(self.inspection.as_ref(), URI, fixture);
        let fix = quick_fix_with_id(self.inspection.as_ref(), IMPORT_CLASS_FIX_ID);
        problems[0]
            .fixes
            .iter()
            .map(|bound| {
                let context = fix_context(&document, &problems[0], bound, None);
                let presentation = fix.present(&Context::background(), &context);
                let presentation = presentation.unwrap().unwrap();
                assert_eq!(presentation.preferred, problems[0].fixes.len() == 1);
                presentation.title
            })
            .collect()
    }

    fn fixes(&self, before: &str, title: &str, after: &str) {
        let presentation = check_fix(
            self.inspection.as_ref(),
            URI,
            before,
            IMPORT_CLASS_FIX_ID,
            after,
        );
        assert_eq!(presentation.title, title);
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = self.index.close();
    }
}

#[test]
fn a_class_with_one_match_is_imported() {
    let project = Project::new(CLASSES);
    let title = r"Import 'App\Entity\OrderEntity'";
    project.fixes(
        r"<?php
namespace App;
use Other\Context;
function f({|php.undefined:OrderEntity|} $order, Context $context): void {}",
        title,
        r"<?php
namespace App;
use Other\Context;
use App\Entity\OrderEntity;
function f(OrderEntity $order, Context $context): void {}",
    );
    project.fixes(
        r"<?php
declare(strict_types=1);

new {|php.undefined:OrderEntity|}();",
        title,
        r"<?php
declare(strict_types=1);

use App\Entity\OrderEntity;

new OrderEntity();",
    );
    // The import goes to the namespace of the use.
    project.fixes(
        r"<?php
namespace A { use Other\Context; }
namespace B { new {|php.undefined:OrderEntity|}(); }",
        title,
        r"<?php
namespace A { use Other\Context; }
namespace B {

use App\Entity\OrderEntity; new OrderEntity(); }",
    );
    let problem = project.problem(r"<?php new {|php.undefined:OrderEntity|}();");
    assert_eq!(
        problem.message,
        r"Undefined class OrderEntity. Did you mean 'App\Entity\OrderEntity'?"
    );
}

#[test]
fn a_global_class_gets_a_backslash() {
    Project::new(CLASSES).fixes(
        r"<?php
namespace App;
new {|php.undefined:GlobalThing|}();",
        r"Replace with '\GlobalThing'",
        r"<?php
namespace App;
new \GlobalThing();",
    );
}

#[test]
fn every_class_of_the_name_is_offered() {
    let project = Project::new(CLASSES);
    let fixture = "<?php\nnamespace App;\nnew {|php.undefined:Context|}();";
    // The own package first, deprecated classes last.
    assert_eq!(
        project.titles(fixture),
        [
            r"Import 'App\Api\Context'",
            r"Import 'Other\Context'",
            r"Import 'App\Old\Context'",
        ]
    );
    assert_eq!(project.problem(fixture).message, "Undefined class Context");
}

#[test]
fn traits_are_offered_only_where_a_class_uses_them() {
    let project = Project::new(CLASSES);
    assert_eq!(
        project.titles("<?php\nnamespace App;\nclass A { use {|php.undefined:Loads|}; }"),
        [r"Import 'App\Entity\Loads'"]
    );
    assert_eq!(
        project.titles("<?php\nnamespace App;\nnew {|php.undefined:Loads|}();"),
        [r"Import 'Other\Loads'"]
    );
}

#[test]
fn common_names_offer_a_limited_list() {
    use std::fmt::Write as _;
    let mut classes = String::from("<?php\n");
    for number in 0..15 {
        writeln!(
            classes,
            "namespace P{number:02} {{ class Configuration {{}} }}"
        )
        .unwrap();
    }
    let titles = Project::new(&classes)
        .titles("<?php\nnamespace App;\nnew {|php.undefined:Configuration|}();");
    assert_eq!(titles.len(), 10);
}
