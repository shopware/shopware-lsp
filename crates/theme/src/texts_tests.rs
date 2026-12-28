use serde_json::{Value, json};

use super::*;

const THEME: &str = r#"{
  "config": {
    "tabs": {
      "look": {"label": {"en-GB": "Look"}}
    },
    "blocks": {
      "shape": {
        "label": {
          "en-GB": "Shape",
          "de-DE": "Form"
        }
      },
      "themeColors": {
        "label": {"en-GB": "Colors"},
        "order": 1
      },
      "unused": {"label": {"en-GB": "Unused"}}
    },
    "sections": {
      "edges": {"order": 2, "label": {"en-GB": "Edges"}}
    },
    "fields": {
      "radius": {
        "label": {"en-GB": "Radius"},
        "type": "text",
        "helpText": {"en-GB": "In \"px\""},
        "tab": "look",
        "block": "shape",
        "section": "edges"
      },
      "bar": {
        "type": "select",
        "custom": {
          "options": [
            {"value": "a", "label": {"en-GB": "A"}},
            {"label": {"en-GB": "B"}, "value": "b"}
          ]
        }
      },
      "sw-color-price": {"label": {"en-GB": "Prices"}}
    }
  }
}
"#;

fn storefront() -> ThemePlaces {
    let mut places = ThemePlaces::default();
    places.extend_storefront();
    places
}

fn texts(source: &str) -> ThemeTexts {
    theme_texts(source, "Plant", &storefront()).unwrap()
}

fn without_texts(source: &str) -> String {
    let mut result = source.to_owned();
    for range in texts(source).removals.iter().rev() {
        result.replace_range(std::ops::Range::<usize>::from(*range), "");
    }
    result
}

#[test]
fn the_snippets_are_keyed_as_the_theme_manager_reads_them() {
    let texts = texts(THEME);
    let snippets: Vec<(&str, Value)> = texts
        .snippets
        .iter()
        .map(|(locale, snippets)| {
            let snippets = serde_json::from_str(&snippets.to_json()).unwrap();
            (locale.as_str(), snippets)
        })
        .collect();
    let expected = json!({"sw-theme": {"Plant": {
        "look": {
            "label": "Look",
            "shape": {
                "label": "Shape",
                "edges": {
                    "label": "Edges",
                    "radius": {"label": "Radius", "helpText": "In \"px\""}
                }
            }
        },
        "default": {
            // The Storefront has fields in this block, this theme none.
            "themeColors": {"label": "Colors"},
            // The price keeps the block it has in the Storefront.
            "eCommerce": {"default": {"sw-color-price": {"label": "Prices"}}},
            "default": {"default": {"bar": {"0": {"label": "A"}, "1": {"label": "B"}}}}
        }
    }}});
    let german = json!({"sw-theme": {"Plant": {"look": {"shape": {"label": "Form"}}}}});
    assert_eq!(snippets, [("en-GB", expected), ("de-DE", german)]);
    assert_eq!(texts.keys.len(), 9);
}

#[test]
fn the_texts_are_removed_and_the_rest_stays() {
    assert_eq!(
        without_texts(THEME),
        r#"{
  "config": {
    "tabs": {
      "look": {}
    },
    "blocks": {
      "shape": {},
      "themeColors": {
        "order": 1
      },
      "unused": {"label": {"en-GB": "Unused"}}
    },
    "sections": {
      "edges": {"order": 2}
    },
    "fields": {
      "radius": {
        "type": "text",
        "tab": "look",
        "block": "shape",
        "section": "edges"
      },
      "bar": {
        "type": "select",
        "custom": {
          "options": [
            {"value": "a"},
            {"value": "b"}
          ]
        }
      },
      "sw-color-price": {}
    }
  }
}
"#
    );
    let field = |entries: &str| format!("{{\"config\":{{\"fields\":{{\"a\":{{{entries}}}}}}}}}");
    let label = "\"label\":{\"en-GB\":\"A\"}";
    let help = "\"helpText\":{\"en-GB\":\"A\"}";
    for (before, after) in [
        (
            format!("{label},{help},\"type\":\"text\""),
            "\"type\":\"text\"",
        ),
        (
            format!("\"type\":\"text\",{label},{help}"),
            "\"type\":\"text\"",
        ),
        (
            format!("{label},\"type\":\"text\",{help}"),
            "\"type\":\"text\"",
        ),
        (format!("{help} , {label}"), ""),
    ] {
        assert_eq!(without_texts(&field(&before)), field(after));
    }
}

#[test]
fn a_group_of_the_theme_replaces_an_inherited_one() {
    let mut places = storefront();
    places.extend(r#"{"config": {"fields": {"a": {"tab": "t", "block": "b"}}}}"#);
    let key = |own: &str| {
        let source = format!(
            "{{\"config\": {{\"fields\": {{\"a\": {{\"label\": {{\"en-GB\": \"A\"}}{own}}}}}}}}}"
        );
        let texts = theme_texts(&source, "Plant", &places).unwrap();
        let json: Value = serde_json::from_str(&texts.snippets[0].1.to_json()).unwrap();
        json["sw-theme"]["Plant"].clone()
    };
    let field = json!({"default": {"a": {"label": "A"}}});
    assert_eq!(key(""), json!({"t": {"b": field}}));
    assert_eq!(key(", \"block\": \"c\""), json!({"t": {"c": field}}));
    assert_eq!(key(", \"tab\": null"), json!({"default": {"b": field}}));
}

#[test]
fn what_shopware_does_not_read_stays() {
    let texts = |label: &str| {
        let source = format!("{{\"config\": {{\"fields\": {{\"a\": {{\"label\": {label}}}}}}}}}");
        theme_texts(&source, "Plant", &ThemePlaces::default())
    };
    for label in [
        "\"Text\"",
        "{\"english\": \"A\"}",
        "{\"en-GB\": 1}",
        "{\"en-GB\": \"A\", \"EN\": \"A\"}",
        "{\"en-GB\": \"A\"",
    ] {
        assert_eq!(texts(label), None, "{label}");
    }
    for locale in ["de", "de-DE", "es-419", "zh-Hant-TW", "en_GB"] {
        assert!(texts(&format!("{{\"{locale}\": \"A\"}}")).is_some());
    }
}

#[test]
fn inheritance_and_the_fit_into_a_snippet_file() {
    assert_eq!(config_inheritance("{}"), ["Storefront"]);
    assert_eq!(
        config_inheritance(r#"{"configInheritance": ["@Storefront", "@Base"]}"#),
        ["Storefront", "Base"]
    );
    let source = r#"{"config": {"fields": {"a": {"label": {"en-GB": "A"}}}}}"#;
    let snippets = &texts(source).snippets[0].1;
    for (existing, fits) in [
        (json!({}), true),
        (json!({"sw-theme": {"Plant": {}}}), true),
        (json!({"sw-theme": "a"}), false),
        (json!([]), false),
    ] {
        assert_eq!(snippets.fit_into(&existing), fits, "{existing}");
    }
}
