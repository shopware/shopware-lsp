use super::support::{TestClient, file_uri};
use crate::workspace_factory_in;
use serde_json::{Value, json};
use std::fs;
use swlsp_lsp::Server;

#[test]
fn phpunit_navigation_and_missing_test_action_follow_live_documents() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let dir = root.path();
    for folder in [
        ".config",
        "src/Service",
        "tests/unit/Service",
        "tests/integration/Service",
    ] {
        fs::create_dir_all(dir.join(folder)).unwrap();
    }
    fs::write(dir.join(".config/shopware-lsp.yaml"), "version: 1\n").unwrap();
    fs::write(
        dir.join("composer.json"),
        r#"{
            "autoload":{"psr-4":{"App\\":"src/"}},
            "autoload-dev":{"psr-4":{
                "App\\Tests\\Unit\\":"tests/unit/",
                "App\\Tests\\Integration\\":"tests/integration/"
            }}
        }"#,
    )
    .unwrap();
    fs::write(
        dir.join("src/Service/composer.json"),
        r#"{"autoload":{"psr-4":{"App\\Service\\":""}}}"#,
    )
    .unwrap();
    fs::write(
        dir.join("composer.lock"),
        r#"{"packages-dev":[{"name":"phpunit/phpunit","version":"10.5.0"}]}"#,
    )
    .unwrap();
    let source = dir.join("src/Service/Cart.php");
    let unit = dir.join("tests/unit/Service/CartTest.php");
    let integration = dir.join("tests/integration/Service/CartTest.php");
    let class = "<?php namespace App\\Service;\n/* 🛒 */ class Cart {}";
    let test = "<?php namespace App\\Tests\\Unit\\Service;\nuse PHPUnit\\Framework\\TestCase;\nclass CartTest extends TestCase {}";
    fs::write(&source, class).unwrap();
    fs::write(&unit, test).unwrap();
    fs::write(
        &integration,
        test.replace("Unit\\Service", "Integration\\Service"),
    )
    .unwrap();
    let server = Server::new(None, "", "test");
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(dir, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let uri = file_uri(&source);
    let unit_uri = file_uri(&unit);
    client.open(&uri, 1, class);
    let lenses =
        |uri: &str| client.call("textDocument/codeLens", json!({"textDocument":{"uri":uri}}));
    let lens = lenses(&uri);
    assert_eq!(
        lens[0]["command"]["arguments"][0],
        json!([
            format!("{}#3", file_uri(&integration)),
            format!("{unit_uri}#3")
        ]),
        "{lens}"
    );
    assert_eq!(
        lens[0]["range"]["start"]["character"],
        "/* 🛒 */ class ".encode_utf16().count()
    );
    client.open(
        &unit_uri,
        1,
        &test.replace("class CartTest", "\nclass CartTest"),
    );
    assert_eq!(
        lenses(&unit_uri)[0]["command"]["arguments"][0],
        json!([format!("{uri}#2")])
    );
    assert_eq!(
        lenses(&uri)[0]["command"]["arguments"][0][1],
        format!("{unit_uri}#4")
    );
    client.change(
        &unit_uri,
        2,
        "<?php namespace App\\Tests\\Unit\\Service; class CartTest {}",
    );
    assert_eq!(
        lenses(&uri)[0]["command"]["arguments"][0],
        json!([format!("{}#3", file_uri(&integration))])
    );
    let other = file_uri(&dir.join("src/Service/Price.php"));
    client.open(&other, 1, &class.replace("Cart", "Price"));
    let actions = |uri: &str| {
        let pos = json!({"line":1,"character":16});
        let items = client.call(
            "textDocument/codeAction",
            json!({
                "textDocument":{"uri":uri},
                "range":{"start":pos,"end":pos},
                "context":{"diagnostics":[],"only":["refactor.rewrite"]}
            }),
        );
        items
            .as_array()
            .into_iter()
            .flatten()
            .find(|a| {
                a["title"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("Create PHPUnit")
            })
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert!(actions(&uri).is_null());
    let create = actions(&other);
    let dest = dir.join("tests/unit/Service/PriceTest.php");
    let changes = &create["edit"]["documentChanges"];
    assert_eq!(changes[0]["kind"], "create", "{create}");
    assert_eq!(changes[0]["uri"], file_uri(&dest));
    assert!(
        changes[1]["edits"][0]["newText"]
            .as_str()
            .unwrap()
            .contains("namespace App\\Tests\\Unit\\Service;")
    );
    assert!(
        changes[1]["edits"][0]["newText"]
            .as_str()
            .unwrap()
            .contains(r"#[\PHPUnit\Framework\Attributes\CoversClass(\App\Service\Price::class)]")
    );
    assert!(!dest.exists());
    let resolve = |a: Value| client.call("codeAction/resolve", a);
    assert_eq!(resolve(create.clone())["edit"], create["edit"]);
    client.change(
        &other,
        2,
        "<?php namespace App\\Service; class Different {}",
    );
    assert!(resolve(create.clone())["disabled"].is_object());
    client.change(&other, 3, &class.replace("Cart", "Price"));
    fs::write(&dest, "<?php // existing").unwrap();
    assert!(resolve(create)["disabled"].is_object());
    assert!(actions(&other).is_null());
    client.call("shutdown", json!({}));
    client.notify("exit", json!({}));
    client.shutdown().unwrap();
}

#[test]
fn covers_class_overrides_names_and_follows_live_attributes() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let dir = root.path();
    for folder in [".config", "src", "tests"] {
        fs::create_dir_all(dir.join(folder)).unwrap();
    }
    fs::write(dir.join(".config/shopware-lsp.yaml"), "version: 1\n").unwrap();
    fs::write(
        dir.join("composer.json"),
        r#"{
        "autoload":{"psr-4":{"App\\":"src/"}},
        "autoload-dev":{"psr-4":{"Specs\\":"tests/"}}
    }"#,
    )
    .unwrap();
    let cart = "<?php namespace App;\nclass Cart {}";
    let price = cart.replace("Cart", "Price");
    let unrelated = cart.replace("Cart", "Wrong");
    let suite = r"<?php namespace Specs;
use App\Cart as Basket;
use PHPUnit\Framework\Attributes\CoversClass as Covers;
#[Covers(Basket::class)]
#[Covers(className: \App\Price::class)]
#[Covers(Basket::class)]
class WrongTest extends \PHPUnit\Framework\TestCase {}";
    let write = |path: &str, source: &str| {
        let file = dir.join(path);
        fs::write(&file, source).unwrap();
        file_uri(&file)
    };
    let a = write("src/Cart.php", cart);
    let b = write("src/Price.php", &price);
    let c = write("src/Wrong.php", &unrelated);
    let test = write("tests/WrongTest.php", suite);
    write(
        "tests/NotATest.php",
        &suite.replace(
            "WrongTest extends \\PHPUnit\\Framework\\TestCase",
            "NotATest",
        ),
    );
    write(
        "tests/Other.php",
        &suite
            .replace("WrongTest", "Other")
            .replace("PHPUnit\\Framework\\Attributes", "Vendor"),
    );
    let server = Server::new(None, "", "test");
    server.set_workspace_factory(workspace_factory_in(cache.path().to_path_buf()));
    let client = TestClient::start(&server);
    client.initialize(dir, json!({}));
    client.wait_notification("shopware/indexingCompleted");
    let targets = |uri: &str| {
        let lenses = client.call("textDocument/codeLens", json!({"textDocument":{"uri":uri}}));
        lenses[0]["command"]["arguments"][0].clone()
    };
    let create = || {
        let pos = json!({"line":1,"character":7});
        let actions = client.call(
            "textDocument/codeAction",
            json!({
                "textDocument":{"uri":a},"range":{"start":pos,"end":pos},
                "context":{"diagnostics":[],"only":["refactor.rewrite"]}
            }),
        );
        actions.to_string().contains("Create PHPUnit test")
    };
    client.open(&a, 1, cart);
    client.open(&b, 1, &price);
    client.open(&c, 1, &unrelated);
    // An unrelated open document mentioning CoversClass without a file URI must
    // not suppress coverage lookup on valid classes.
    client.open(
        "untitled:Scratch.php",
        1,
        "<?php #[CoversClass(Cart::class)] class Scratch {}",
    );
    assert_eq!(targets(&a), json!([format!("{test}#7")]));
    assert_eq!(targets(&b), targets(&a));
    assert!(targets(&c).is_null());
    assert!(!create());
    client.open(&test, 1, suite);
    assert_eq!(targets(&test), json!([format!("{a}#2"), format!("{b}#2")]));
    client.change(&test, 2, &suite.replace("Basket::class", "Basket::OTHER"));
    assert_eq!(targets(&test), json!([format!("{b}#2")]));
    assert!(targets(&a).is_null());
    assert!(create());
    let fresh = file_uri(&dir.join("tests/ArbitraryFile.php"));
    client.open(&fresh, 1, &suite.replace("WrongTest", "CheckoutSpec"));
    assert_eq!(targets(&a), json!([format!("{fresh}#7")]));
    assert!(!create());
    assert_eq!(targets(&fresh), json!([format!("{a}#2"), format!("{b}#2")]));
    let new_source = file_uri(&dir.join("src/Live.php"));
    client.open(&new_source, 1, &cart.replace("Cart", "Live"));
    client.change(
        &fresh,
        2,
        &suite
            .replace("WrongTest", "CheckoutSpec")
            .replace("App\\Cart", "App\\Live")
            .replace("App\\Price", "App\\Live"),
    );
    assert_eq!(targets(&fresh), json!([format!("{new_source}#2")]));
    assert_eq!(targets(&new_source), json!([format!("{fresh}#7")]));
    client.change(&new_source, 2, &cart.replace("Cart", "Different"));
    assert!(targets(&fresh).is_null());
    client.call("shutdown", json!({}));
    client.notify("exit", json!({}));
    client.shutdown().unwrap();
}
