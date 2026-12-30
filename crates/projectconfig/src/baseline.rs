//! The findings `check` already knows: a committed file with the number of
//! findings per file and rule.

use std::collections::BTreeMap;

use saphyr::{MarkedYaml, YamlData, YamlLoader};
use saphyr_parser::Parser;

/// Below the directory whose files the baseline covers.
pub const BASELINE_RELATIVE_PATH: &str = ".config/shopware-lsp-baseline.yaml";

const HEADER: &str = "\
# Known findings, hidden by `shopware-lsp check`: their number per file and rule.
# Written by `shopware-lsp check --update-baseline PATH`.
";

/// Findings per rule, by file. Paths are relative to the directory that has
/// the `.config` directory, with forward slashes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Baseline {
    pub files: BTreeMap<String, BTreeMap<String, usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BaselineError {
    #[error("{0}")]
    Syntax(String),
    #[error("line {0}: expected a file with a number of findings per rule")]
    Shape(usize),
}

impl Baseline {
    pub fn decode(text: &str) -> Result<Self, BaselineError> {
        let mut parser = Parser::new_from_str(text);
        let mut loader = YamlLoader::<MarkedYaml>::default();
        parser
            .load(&mut loader, false)
            .map_err(|error| BaselineError::Syntax(error.to_string()))?;
        let mut baseline = Self::default();
        let documents = loader.into_documents();
        let Some(document) = documents.first() else {
            return Ok(baseline);
        };
        for (path, rules) in entries(document)? {
            let mut counts = BTreeMap::new();
            for (rule, count) in entries(rules)? {
                let count = count
                    .data
                    .as_integer()
                    .and_then(|count| usize::try_from(count).ok())
                    .ok_or_else(|| shape(count))?;
                counts.insert(rule, count);
            }
            baseline.files.insert(path, counts);
        }
        Ok(baseline)
    }

    /// Sorted, with one line per file and rule, so that an update changes
    /// only the lines whose findings changed.
    pub fn encode(&self) -> String {
        let mut text = HEADER.to_owned();
        for (path, rules) in &self.files {
            text.push_str(&format!("{}:\n", scalar(path)));
            for (rule, count) in rules {
                text.push_str(&format!("  {}: {count}\n", scalar(rule)));
            }
        }
        text
    }
}

fn shape(node: &MarkedYaml) -> BaselineError {
    BaselineError::Shape(node.span.start.line())
}

/// The entries of a mapping with text keys; none for an empty node.
fn entries<'a, 'input>(
    node: &'a MarkedYaml<'input>,
) -> Result<Vec<(String, &'a MarkedYaml<'input>)>, BaselineError> {
    if node.data.is_null() {
        return Ok(Vec::new());
    }
    let YamlData::Mapping(mapping) = &node.data else {
        return Err(shape(node));
    };
    mapping
        .iter()
        .map(|(key, value)| {
            let key = key.data.as_str().ok_or_else(|| shape(key))?;
            Ok((key.to_owned(), value))
        })
        .collect()
}

/// `value` as a YAML key, quoted unless it can only be read as text.
fn scalar(value: &str) -> String {
    let plain = value.starts_with(|first: char| first.is_ascii_alphabetic())
        && value.contains(['.', '/'])
        && value
            .chars()
            .all(|char| char.is_ascii_alphanumeric() || "._/-".contains(char));
    if plain {
        value.to_owned()
    } else {
        // A JSON string is a YAML double-quoted scalar.
        serde_json::Value::from(value).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_baseline_survives_encoding() {
        let mut baseline = Baseline::default();
        for path in [
            "src/b.php",
            "src/a: #1 \"ü\".php",
            "1.5",
            "null",
            ".config/x.yaml",
        ] {
            baseline.files.insert(
                path.to_owned(),
                BTreeMap::from([("php.undefined".to_owned(), 2), ("42".to_owned(), 1)]),
            );
        }
        assert_eq!(Baseline::decode(&baseline.encode()), Ok(baseline));
        assert_eq!(
            Baseline::decode(&Baseline::default().encode()),
            Ok(Baseline::default())
        );
    }

    #[test]
    fn the_file_is_sorted_and_plain() {
        let text = "src/b.php: {php.undefined: 2, admin.x: 1}\nsrc/a.php:\n  php.parse: 1\n";
        assert_eq!(
            Baseline::decode(text).unwrap().encode(),
            format!(
                "{HEADER}src/a.php:\n  php.parse: 1\nsrc/b.php:\n  admin.x: 1\n  php.undefined: 2\n"
            )
        );
    }

    #[test]
    fn other_content_is_an_error() {
        for (text, line) in [
            ("- src/a.php\n", 1),
            ("src/a.php:\n  php.parse: many\n", 2),
            ("src/a.php:\n  php.parse: -1\n", 2),
        ] {
            assert_eq!(Baseline::decode(text), Err(BaselineError::Shape(line)));
        }
        assert!(matches!(
            Baseline::decode("a: [\n"),
            Err(BaselineError::Syntax(_))
        ));
    }
}
