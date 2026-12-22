use super::*;
use std::fs;
use swlsp_indexer::{Indexer, ParsedFile};
use swlsp_lsp_protocol::{FileRename, RenameFilesParams};
use tempfile::{TempDir, tempdir};

struct Project {
    dir: TempDir,
    cache: TempDir,
    php: PhpIndex,
}

fn project() -> Project {
    let dir = tempdir().unwrap();
    let cache = tempdir().unwrap();
    fs::write(
        dir.path().join("composer.json"),
        r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#,
    )
    .unwrap();
    let php = PhpIndex::open_project::<&str>(cache.path(), None, dir.path(), &[], &[]).unwrap();
    Project { dir, cache, php }
}

impl Project {
    fn path(&self, name: &str) -> String {
        self.dir.path().join(name).to_string_lossy().into_owned()
    }
    fn write(&self, name: &str, text: &str) {
        let path = self.path(name);
        fs::create_dir_all(Path::new(&path).parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        self.php
            .index(&ParsedFile::new(&path, text.as_bytes().to_vec()))
            .unwrap();
    }
    fn run(
        &self,
        from: &str,
        to: &str,
        documents: Vec<Arc<TextDocument>>,
    ) -> Option<WorkspaceEdit> {
        ClassMove(self.php.clone())
            .will_rename_files(
                &Context::background(),
                &FileRenameRequest {
                    params: RenameFilesParams {
                        files: vec![FileRename {
                            old_uri: file_uri(&self.path(from)),
                            new_uri: file_uri(&self.path(to)),
                        }],
                    },
                    documents,
                },
            )
            .unwrap()
    }
    fn apply(&self, edit: &WorkspaceEdit, name: &str, source: &str) -> String {
        let doc = TextDocument::new(file_uri(&self.path(name)), source, 1);
        let mut result = source.to_owned();
        for e in edit.changes[&doc.uri].iter().rev() {
            let offset = |p: swlsp_lsp_protocol::Position| {
                doc.line_index().offset_utf16(p.line, p.character) as usize
            };
            result.replace_range(offset(e.range.start)..offset(e.range.end), &e.new_text);
        }
        assert!(
            swlsp_parser_php::parse(&result).errors.is_empty(),
            "{result}"
        );
        result
    }
}

#[test]
fn moves_class_and_preserves_resolved_names_in_open_and_closed_files() {
    let p = project();
    let source = r#"<?php
namespace App\Old;
use Vendor\ParentClass as Base;
class Item extends Base {
    public function copy(Other $other): Item {return new Item();}
}"#;
    p.write("src/Old/Item.php", source);
    let usage = r#"<?php namespace Client; use App\Old\Item as Product; new Product(); new \App\Old\Item();"#;
    p.write("src/Use.php", usage);
    let doc = r#"<?php namespace App\Old; /** @return list<Item> Item */ function test() {}"#;
    p.write("src/Doc.php", doc);
    let grouped = "<?php namespace Client;\r\n    use App\\Old\\{Item, Other}; new Item();";
    p.write("src/Group.php", grouped);
    let live = r#"<?php namespace App\Old; /* 🦀 */ new Item(); echo 'Item';"#;
    let open = Arc::new(TextDocument::new(
        file_uri(&p.path("src/Live.php")),
        live,
        3,
    ));
    let edit = p
        .run("src/Old/Item.php", "src/NewDir/Product.php", vec![open])
        .unwrap();
    assert_eq!(
        p.apply(&edit, "src/Old/Item.php", source),
        r#"<?php
namespace App\NewDir;
use Vendor\ParentClass as Base;
class Product extends Base {
    public function copy(\App\Old\Other $other): Product {return new Product();}
}"#
    );
    assert_eq!(
        p.apply(&edit, "src/Use.php", usage),
        usage.replace("App\\Old\\Item", "App\\NewDir\\Product")
    );
    assert_eq!(
        p.apply(&edit, "src/Live.php", live),
        live.replace("new Item", "new \\App\\NewDir\\Product")
    );
    assert_eq!(
        p.apply(&edit, "src/Doc.php", doc),
        doc.replace("<Item>", "<\\App\\NewDir\\Product>")
    );
    assert_eq!(
        p.apply(&edit, "src/Group.php", grouped),
        grouped.replace(
            "use App\\Old\\{Item, Other};",
            "use App\\NewDir\\Product as Item;\r\n    use App\\Old\\Other;"
        )
    );
    p.php.close().unwrap();
}

#[test]
fn rejects_ambiguous_or_conflicting_moves_and_tracks_cache_changes() {
    let mut p = project();
    let old = "src/Item.php";
    p.write(old, "<?php namespace App; class Item {}");
    p.write("src/Dep.php", r"<?php use App\Item;");
    p.php.close().unwrap();
    p.php = PhpIndex::open_project::<&str>(p.cache.path(), None, p.dir.path(), &[], &[]).unwrap();
    assert!(
        p.run(old, "src/Sub/Item.php", vec![])
            .unwrap()
            .changes
            .contains_key(&file_uri(&p.path("src/Dep.php")))
    );
    p.write("src/Dep.php", "<?php class Other {}");
    assert!(p.php.class_usage_paths("App\\Item").unwrap().is_empty());
    p.write("src/Dep.php", r"<?php use App\Item;");
    p.php.removed_files(&[p.path("src/Dep.php")]).unwrap();
    assert!(p.php.class_usage_paths("App\\Item").unwrap().is_empty());
    assert!(p.run(old, "src/String.php", vec![]).is_none());
    assert!(p.run(old, "unmapped/Item.php", vec![]).is_none());
    assert!(p.run(old, "src/Bad-Path/Item.php", vec![]).is_none());
    p.write("src/Already.php", "<?php namespace App; class Already {}");
    assert!(p.run(old, "src/Already.php", vec![]).is_none());
    p.write(old, "<?php namespace App; class Item {} class Another {}");
    assert!(p.run(old, "src/Sub/Item.php", vec![]).is_none());
    p.php.close().unwrap();
}

#[test]
fn plugin_move_preserves_namespace_dependencies_and_unaliased_imports() {
    let p = project();
    let plugin = "custom/plugins/Shop";
    let manifest = p.path(&format!("{plugin}/composer.json"));
    fs::create_dir_all(Path::new(&manifest).parent().unwrap()).unwrap();
    fs::write(manifest, r#"{"autoload":{"psr-4":{"Shop\\":"src/"}}}"#).unwrap();
    let from = "custom/plugins/Shop/src/Widget.php";
    let to = "custom/plugins/Shop/src/Tools/Panel.php";
    let src = r"<?php namespace Shop; use Vendor\Helpers as H; class Widget { public function run(): void { render(VERSION); H\run(); } }";
    p.write(from, src);
    p.write(
        "custom/plugins/Shop/src/functions.php",
        r"<?php namespace Shop; const VERSION=1; function render($v) {}",
    );
    let consumer = r"<?php namespace App; use Shop\Widget; new Widget();";
    p.write("src/Caller.php", consumer);
    let edit = p.run(from, to, vec![]).unwrap();
    assert_eq!(
        p.apply(&edit, from, src),
        r"<?php namespace Shop\Tools; use Vendor\Helpers as H; class Panel { public function run(): void { \Shop\render(\Shop\VERSION); H\run(); } }"
    );
    assert_eq!(
        p.apply(&edit, "src/Caller.php", consumer),
        r"<?php namespace App; use Shop\Tools\Panel as Widget; new Widget();"
    );
    p.php.close().unwrap();
}

#[test]
fn moves_class_with_instanceof_leading_group_comment_and_rich_phpdocs() {
    let p = project();
    let source = r#"<?php
namespace App\Old;
class Item {
    public function check(mixed $x): bool {
        return $x instanceof Sub\Other;
    }
}
"#;
    p.write("src/Old/Item.php", source);
    let leading_comment_group =
        "<?php\nnamespace Client;\n// imports\nuse App\\Old\\{Item, Other};\nnew Item();\n";
    p.write("src/LeadingGroup.php", leading_comment_group);
    let phpdoc_caller = r#"<?php
namespace App\Old;
/**
 * @template T of Item
 * @mixin Item
 */
class Caller {
    /**
     * @return callable(Item): Item | null description
     */
    public function run() {}

    /**
     * @return array{
     *     item: Item,
     * } trailing description
     */
    public function shape(): array { return []; }
}
"#;
    p.write("src/Old/Caller.php", phpdoc_caller);

    let edit = p
        .run("src/Old/Item.php", "src/NewDir/Product.php", vec![])
        .unwrap();
    assert_eq!(
        p.apply(&edit, "src/Old/Item.php", source),
        r#"<?php
namespace App\NewDir;
class Product {
    public function check(mixed $x): bool {
        return $x instanceof \App\Old\Sub\Other;
    }
}
"#
    );
    assert_eq!(
        p.apply(&edit, "src/LeadingGroup.php", leading_comment_group),
        "<?php\nnamespace Client;\n// imports\nuse App\\NewDir\\Product as Item;\nuse App\\Old\\Other;\nnew Item();\n"
    );
    assert_eq!(
        p.apply(&edit, "src/Old/Caller.php", phpdoc_caller),
        r#"<?php
namespace App\Old;
/**
 * @template T of \App\NewDir\Product
 * @mixin \App\NewDir\Product
 */
class Caller {
    /**
     * @return callable(\App\NewDir\Product): \App\NewDir\Product | null description
     */
    public function run() {}

    /**
     * @return array{
     *     item: \App\NewDir\Product,
     * } trailing description
     */
    public function shape(): array { return []; }
}
"#
    );

    // An inline comment inside a grouped `use` still aborts safely.
    p.write(
        "src/LeadingGroup.php",
        "<?php\nnamespace Client;\nuse App\\Old\\{/* keep */ Item, Other};\nnew Item();\n",
    );
    assert!(
        p.run("src/Old/Item.php", "src/NewDir/Product.php", vec![])
            .is_none()
    );
    p.php.close().unwrap();
}

#[test]
fn class_sites_handles_workspace_under_vendor_parent_and_skips_builtins_and_templates() {
    let outer = tempdir().unwrap();
    let root = outer.path().join("vendor").join("project");
    let cache = tempdir().unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("vendor/pkg")).unwrap();
    fs::write(
        root.join("composer.json"),
        r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#,
    )
    .unwrap();
    let php = PhpIndex::open_project::<&str>(cache.path(), None, &root, &[], &[]).unwrap();
    let old = root.join("src/Item.php");
    let caller = root.join("src/Caller.php");
    let vendored = root.join("vendor/pkg/Lib.php");
    let old_src = "<?php namespace App; class Item {}";
    let caller_src = r#"<?php
namespace App;
use DateTimeInterface;
/** @template TItem */
class Caller {
    /** @param TItem $x @return \Exception|Item */
    public function f($x, DateTimeInterface $d) { return new Item(); }
}
"#;
    let vendor_src = "<?php namespace Pkg; use App\\Item; new Item();";
    for (p, src) in [
        (&old, old_src),
        (&caller, caller_src),
        (&vendored, vendor_src),
    ] {
        fs::write(p, src).unwrap();
        let path_str = p.to_string_lossy().into_owned();
        php.index(&ParsedFile::new(&path_str, src.as_bytes().to_vec()))
            .unwrap();
    }
    assert_eq!(
        php.class_usage_paths("App\\Item").unwrap(),
        vec![caller.to_string_lossy().into_owned()]
    );
    assert!(
        php.class_usage_paths("DateTimeInterface")
            .unwrap()
            .is_empty()
    );
    assert!(php.class_usage_paths("Exception").unwrap().is_empty());
    assert!(php.class_usage_paths("App\\TItem").unwrap().is_empty());

    let edit = ClassMove(php.clone())
        .will_rename_files(
            &Context::background(),
            &FileRenameRequest {
                params: RenameFilesParams {
                    files: vec![FileRename {
                        old_uri: file_uri(&old.to_string_lossy()),
                        new_uri: file_uri(&root.join("src/Sub/Product.php").to_string_lossy()),
                    }],
                },
                documents: vec![],
            },
        )
        .unwrap()
        .unwrap();
    assert!(
        edit.changes
            .contains_key(&file_uri(&caller.to_string_lossy()))
    );
    assert!(
        !edit
            .changes
            .contains_key(&file_uri(&vendored.to_string_lossy()))
    );
    php.close().unwrap();
}
