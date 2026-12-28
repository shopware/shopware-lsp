use serde_json::{Value, json};

use super::*;

fn field(key: &str, kind: &str, value: impl Into<Value>) -> NewThemeField {
    NewThemeField {
        key: key.to_owned(),
        kind: kind.to_owned(),
        value: value.into(),
    }
}

/// `source` with the field, or an empty string when it can't be added. The
/// result must be JSON in which only that field is new.
fn add(source: &str, field: &NewThemeField) -> String {
    let Some((range, text)) = add_theme_field(source, field) else {
        return String::new();
    };
    let mut result = source.to_owned();
    result.replace_range(std::ops::Range::<usize>::from(range), &text);

    let mut after: Value = serde_json::from_str(&result).unwrap();
    let before: Value = serde_json::from_str(source).unwrap();
    let fields = after["config"]["fields"].as_object_mut().unwrap();
    let added = fields.remove(&field.key).unwrap();
    assert_eq!(added["type"], json!(field.kind));
    assert_eq!(added["value"], field.value);
    let known = before["config"]["fields"].as_object();
    assert_eq!(fields.len(), known.map_or(0, |fields| fields.len()));
    result
}

const THEME: &str = r##"{
  "name": "Plant",
  "config": {
    "fields": {
      "accent": {
        "type": "color",
        "value": "#0f0",
        "editable": true,
        "block": "colors",
        "order": 200
      },
      "logo": {
        "type": "media",
        "scss": false,
        "block": "media",
        "order": 5
      },
      "radius": {
        "type": "text",
        "value": "5px",
        "tab": "design",
        "block": "shape"
      }
    }
  }
}
"##;

#[test]
fn a_field_joins_the_last_one_of_its_type() {
    let expected = THEME.replacen(
        "\"order\": 200\n      },\n",
        "\"order\": 200\n      },\n      \"leaf\": {\n        \"type\": \"color\",\n        \"value\": \"#070\",\n        \"editable\": true,\n        \"block\": \"colors\",\n        \"order\": 300\n      },\n",
        1,
    );
    assert_eq!(add(THEME, &field("leaf", "color", "#070")), expected);
}

#[test]
fn a_new_type_joins_the_last_variable() {
    let result = add(THEME, &field("columns", "number", 3));
    assert!(
        result.ends_with(
            "\"block\": \"shape\"\n      },\n      \"columns\": {\n        \"type\": \"number\",\n        \"value\": 3,\n        \"editable\": true,\n        \"tab\": \"design\",\n        \"block\": \"shape\"\n      }\n    }\n  }\n}\n"
        ),
        "{result}"
    );
}

#[test]
fn the_formatting_of_the_file_is_kept() {
    let tabs = THEME.replace("  ", "\t").replace('\n', "\r\n");
    let result = add(&tabs, &field("leaf", "color", "#070"));
    assert!(
        result.contains("\r\n\t\t\t\"leaf\": {\r\n\t\t\t\t\"type\": \"color\",\r\n"),
        "{result}"
    );
    assert!(!result.replace("\r\n", "").contains('\n'));

    assert_eq!(
        add(
            "{\"config\": {\"fields\": {\n  \"a\": {\"type\": \"text\"}\n}}}",
            &field("b", "text", "1px")
        ),
        "{\"config\": {\"fields\": {\n  \"a\": {\"type\": \"text\"},\n  \"b\": { \"type\": \"text\", \"value\": \"1px\", \"editable\": true }\n}}}"
    );
    assert_eq!(
        add(
            "{\"config\":{\"fields\":{\"a\":{\"type\":\"text\"}}}}",
            &field("b", "text", "1px")
        ),
        "{\"config\":{\"fields\":{\"a\":{\"type\":\"text\"}, \"b\": { \"type\": \"text\", \"value\": \"1px\", \"editable\": true }}}}"
    );
}

#[test]
fn missing_objects_are_created() {
    let leaf = field("leaf", "color", "#070");
    let entry = |indent: &str| {
        format!(
            "\"leaf\": {{\n{indent}  \"type\": \"color\",\n{indent}  \"value\": \"#070\",\n{indent}  \"editable\": true\n{indent}}}"
        )
    };
    assert_eq!(
        add("{\n  \"name\": \"Plant\"\n}\n", &leaf),
        format!(
            "{{\n  \"name\": \"Plant\",\n  \"config\": {{\n    \"fields\": {{\n      {}\n    }}\n  }}\n}}\n",
            entry("      ")
        )
    );
    for empty in ["{}", "{\n    }", "[]"] {
        assert_eq!(
            add(
                &format!("{{\n  \"config\": {{\n    \"fields\": {empty}\n  }}\n}}\n"),
                &leaf
            ),
            format!(
                "{{\n  \"config\": {{\n    \"fields\": {{\n      {}\n    }}\n  }}\n}}\n",
                entry("      ")
            )
        );
    }
    let blocks = "{\n  \"config\": {\n    \"blocks\": {\n      \"a\": {}\n    }\n  }\n}\n";
    assert!(add(blocks, &leaf).contains("    },\n    \"fields\": {\n      \"leaf\": {\n"));
    assert!(add("{}", &leaf).starts_with("{\n    \"config\": {\n        \"fields\": {\n"));
}

#[test]
fn a_label_is_written_where_the_theme_has_them() {
    let result = add(
        "{\"config\": {\"fields\": {\n  \"a\": {\n    \"label\": {\"en-GB\": \"A\", \"de-DE\": \"A\"},\n    \"type\": \"text\"\n  }\n}}}",
        &field("card-radius", "text", "5px"),
    );
    let theme: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(
        theme["config"]["fields"]["card-radius"]["label"],
        json!({"en-GB": "Card radius", "de-DE": "Card radius"})
    );
}

#[test]
fn the_order_follows_the_steps_of_the_block() {
    let order = |last: &str| {
        let result = add(
            &format!(
                "{{\"config\": {{\"fields\": {{\"a\": {{\"type\": \"text\", \"order\": {last}}}, \"b\": {{\"type\": \"text\", \"order\": 0, \"block\": \"b\"}}, \"c\": {{\"type\": \"text\", \"order\": 0}}}}}}}}"
            ),
            &field("d", "text", ""),
        );
        serde_json::from_str::<Value>(&result).unwrap()["config"]["fields"]["d"]["order"]
            .as_i64()
            .unwrap()
    };
    assert_eq!([order("300"), order("40"), order("7")], [400, 50, 8]);
}

#[test]
fn nothing_is_added_to_a_file_that_does_not_fit() {
    let leaf = field("leaf_color", "color", "#070");
    for source in [
        "",
        "[]",
        "{\"config\": {\"fields\": {}}",
        "{\"config\": null}",
        "{\"config\": {\"fields\": [1]}}",
        "{\"config\": {\"fields\": {\"leaf-color\": {}}}}",
    ] {
        assert_eq!(add_theme_field(source, &leaf), None, "{source}");
    }
}
