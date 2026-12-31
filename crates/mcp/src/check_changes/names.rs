//! The names a change touches, and the files that mention them.

use std::collections::{BTreeSet, HashMap, HashSet};

use similar::{DiffTag, TextDiff};
use swlsp_lsp_protocol::{DocumentSymbol, SymbolKind};
use swlsp_uriutil::filepath;

/// Shorter words are rarely names.
const MINIMUM_LENGTH: usize = 3;

/// The words of a text that can be names: identifiers, also with hyphens as
/// in `sw-product-list`, and the dotted names of routes, snippets, services
/// and settings, both whole and by part.
pub(super) fn words(text: &str) -> impl Iterator<Item = &str> {
    let in_word =
        |character: char| character.is_alphanumeric() || character == '_' || character == '-';
    text.split(move |character: char| !in_word(character) && character != '.')
        .map(|name| name.trim_matches('.'))
        .flat_map(|name| {
            let whole = name.contains('.').then_some(name);
            whole.into_iter().chain(name.split('.'))
        })
        .map(|word| word.trim_matches('-'))
        .filter(|word| {
            word.len() >= MINIMUM_LENGTH && !word.starts_with(|first: char| first.is_ascii_digit())
        })
}

/// The keys of a JSON file as snippets and settings are named: with the keys
/// around them, separated by dots.
fn json_keys(path: &str, source: &str) -> HashSet<String> {
    fn collect(value: &serde_json::Value, prefix: &str, keys: &mut HashSet<String>) {
        for (key, value) in value.as_object().into_iter().flatten() {
            let key = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            collect(value, &key, keys);
            keys.insert(key);
        }
    }
    let mut keys = HashSet::new();
    if filepath::ext(path) == ".json"
        && let Ok(value) = serde_json::from_str(source)
    {
        collect(&value, "", &mut keys);
    }
    keys
}

/// The names other files may use to refer to what changed.
#[derive(Default)]
pub(super) struct TouchedNames {
    /// What changed or went away. A finding that mentions one of these is
    /// likely to be about the change.
    pub changed: BTreeSet<String>,
    /// What is new. Files that do not know its container cannot miss it, so
    /// the same name there is another thing.
    pub added: BTreeSet<String>,
    /// What contains the change, such as the class of a changed method. Only
    /// finds the files to look at.
    pub containers: BTreeSet<String>,
}

impl TouchedNames {
    /// Adds the names of one changed file. The symbols are those of `before`
    /// and `after`, a missing file being empty.
    pub fn add(
        &mut self,
        path: &str,
        before: (&str, &[DocumentSymbol]),
        after: (&str, &[DocumentSymbol]),
    ) {
        self.add_file_name(path);
        let (old, new) = changed_lines(before.0, after.0);
        self.add_symbols(before.1, &old, &|_| false);
        let known: HashSet<&str> = words(before.0).collect();
        self.add_symbols(after.1, &new, &|name| !known.contains(name));

        let keys = json_keys(path, after.0);
        for key in json_keys(path, before.0).difference(&keys) {
            self.add_changed(key);
        }

        let kept: HashSet<&str> = words(after.0).collect();
        let lines: Vec<&str> = before.0.lines().collect();
        for line in old.iter().filter_map(|line| lines.get(*line as usize)) {
            // Something no longer imported still exists.
            let line = line.trim_start();
            if line.starts_with("use ") || line.starts_with("import ") {
                continue;
            }
            for word in words(line).filter(|word| !kept.contains(word)) {
                self.add_changed(word);
            }
        }
    }

    fn add_changed(&mut self, name: &str) {
        insert_name(&mut self.changed, name);
    }

    /// The names a finding in a file is about when it mentions them.
    /// `mentioned` has the names of the file.
    pub fn concerning<'a>(
        &'a self,
        mentioned: &'a HashSet<&str>,
    ) -> impl Iterator<Item = &'a str> + 'a {
        let related = self
            .containers
            .iter()
            .any(|name| mentioned.contains(name.as_str()));
        let added = related.then_some(&self.added).into_iter().flatten();
        self.changed.iter().chain(added).map(String::as_str)
    }

    /// The innermost symbols on the changed lines, and what contains them.
    fn add_symbols(
        &mut self,
        symbols: &[DocumentSymbol],
        lines: &[u32],
        is_new: &dyn Fn(&str) -> bool,
    ) -> bool {
        let mut found = false;
        for symbol in symbols {
            let touched = lines
                .iter()
                .any(|line| (symbol.range.start.line..=symbol.range.end.line).contains(line));
            if !touched {
                continue;
            }
            found = true;
            let inside = self.add_symbols(&symbol.children, lines, is_new);
            if symbol.kind == SymbolKind::NAMESPACE {
                continue;
            }
            // Magic methods are in every class.
            for name in words(&symbol.name).filter(|name| !name.starts_with("__")) {
                if inside {
                    self.containers.insert(name.to_owned());
                } else if is_new(name) {
                    insert_name(&mut self.added, name);
                } else {
                    self.add_changed(name);
                }
            }
        }
        found
    }

    /// The name of a file is often that of what it declares. Every directory
    /// can have an `index` file, which goes by the name of the directory.
    fn add_file_name(&mut self, path: &str) {
        let stem = |path: &str| {
            let name = filepath::base(path);
            name.split('.').next().unwrap_or_default().to_owned()
        };
        let mut name = stem(path);
        if name == "index" {
            name = stem(&filepath::dir(path));
        }
        for word in words(&name) {
            self.containers.insert(word.to_owned());
        }
    }

    /// The names to look for in other files.
    pub fn wanted(&self) -> HashSet<&str> {
        self.changed
            .iter()
            .chain(&self.containers)
            .map(String::as_str)
            .collect()
    }
}

fn insert_name(names: &mut BTreeSet<String>, name: &str) {
    // A template writes the property `showTitle` as `show-title`.
    if let Some(name) = kebab_case(name) {
        names.insert(name);
    }
    names.insert(name.to_owned());
}

/// The zero-based numbers of the lines only `before` or only `after` has.
pub(super) fn changed_lines(before: &str, after: &str) -> (Vec<u32>, Vec<u32>) {
    let (mut old, mut new) = (Vec::new(), Vec::new());
    for operation in TextDiff::from_lines(before, after).ops() {
        if operation.tag() == DiffTag::Equal {
            continue;
        }
        old.extend(operation.old_range().map(|line| line as u32));
        new.extend(operation.new_range().map(|line| line as u32));
    }
    (old, new)
}

fn kebab_case(name: &str) -> Option<String> {
    let mut result = String::with_capacity(name.len() + 2);
    for character in name.chars() {
        if matches!(character, '_' | '-' | '.') {
            return None;
        }
        if character.is_uppercase() {
            if result.is_empty() {
                return None;
            }
            result.push('-');
        }
        result.extend(character.to_lowercase());
    }
    (result != name).then_some(result)
}

/// The files to look at because they mention a touched name.
#[derive(Default)]
pub(super) struct Mentions {
    pub files: Vec<String>,
    /// Names in so many files that following them would check most of the
    /// project.
    pub too_common: Vec<String>,
}

/// Picks files by the names they mention, those with rare names first.
/// `found` has the names of every file.
pub(super) fn select(
    found: &[(String, Vec<&str>)],
    files_per_name: usize,
    limit: usize,
) -> Mentions {
    let mut by_name: HashMap<&str, Vec<&str>> = HashMap::new();
    for (path, names) in found {
        for name in names {
            by_name.entry(name).or_default().push(path);
        }
    }
    let mut by_name: Vec<_> = by_name.into_iter().collect();
    by_name.sort_by_key(|(name, files)| (files.len(), *name));
    let mut result = Mentions::default();
    let mut seen = HashSet::new();
    for (name, files) in by_name {
        let new = files.iter().filter(|file| !seen.contains(*file)).count();
        if files.len() > files_per_name || seen.len() + new > limit {
            result.too_common.push(name.to_owned());
            continue;
        }
        seen.extend(files);
    }
    result.files = seen.into_iter().map(str::to_owned).collect();
    result.files.sort();
    result.too_common.sort();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use swlsp_lsp_protocol::{Position, Range};

    fn symbol(name: &str, lines: (u32, u32), children: Vec<DocumentSymbol>) -> DocumentSymbol {
        let at = |line| Position { line, character: 0 };
        DocumentSymbol {
            name: name.into(),
            detail: String::new(),
            kind: SymbolKind::METHOD,
            deprecated: false,
            range: Range {
                start: at(lines.0),
                end: at(lines.1),
            },
            selection_range: Range::default(),
            children,
        }
    }

    #[test]
    fn a_changed_method_is_named_with_its_class_as_the_container() {
        let mut names = TouchedNames::default();
        let methods = vec![
            symbol("clear", (1, 1), vec![]),
            symbol("__construct", (2, 2), vec![]),
        ];
        let symbols = [symbol("CacheController", (0, 3), methods)];
        names.add(
            "/p/CacheController.php",
            ("class\nclear(): void\n__construct\n}\n", &symbols),
            ("class\nclear(): int\n__construct $a\n}\n", &symbols),
        );
        assert_eq!(names.changed.iter().collect::<Vec<_>>(), ["clear", "void"]);
        assert_eq!(
            names.containers.iter().collect::<Vec<_>>(),
            ["CacheController"]
        );
    }

    #[test]
    fn a_new_method_concerns_files_that_know_its_class() {
        let mut names = TouchedNames::default();
        let class = |methods| symbol("Status", (0, 3), methods);
        let before = [class(vec![symbol("Success", (1, 1), vec![])])];
        let after = [class(vec![
            symbol("Success", (1, 1), vec![]),
            symbol("Warning", (2, 2), vec![]),
        ])];
        names.add(
            "/p/Status.php",
            ("enum\nSuccess\n}\n", &before),
            ("enum\nSuccess\nWarning\n}\n", &after),
        );
        let concerning = |mentioned| {
            let mentioned = HashSet::from([mentioned]);
            names
                .concerning(&mentioned)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(concerning("Status"), ["Warning"]);
        assert!(concerning("Warning").is_empty());
        assert!(!names.wanted().contains("Warning"));
    }

    #[test]
    fn what_went_away_is_named_also_as_templates_write_it() {
        let mut names = TouchedNames::default();
        names.add(
            "/p/sw-card/index.js",
            ("import Old from 'x';\nshowTitle,\nitems\n", &[]),
            ("items\n", &[]),
        );
        assert_eq!(
            names.changed.iter().collect::<Vec<_>>(),
            ["show-title", "showTitle"]
        );
        assert_eq!(names.containers.iter().collect::<Vec<_>>(), ["sw-card"]);
    }

    #[test]
    fn dotted_names_count_as_a_whole() {
        assert_eq!(
            words("path('frontend.home-page') . 'x'.").collect::<Vec<_>>(),
            ["path", "frontend.home-page", "frontend", "home-page"]
        );
        let mut names = TouchedNames::default();
        names.add(
            "/p/en.json",
            (r#"{"card":{"title":"A"},"title":"B"}"#, &[]),
            (r#"{"card":{},"title":"B"}"#, &[]),
        );
        assert_eq!(names.changed.iter().collect::<Vec<_>>(), ["card.title"]);
    }

    #[test]
    fn common_names_do_not_pull_in_the_project() {
        let file = |name: &str, names: &[&'static str]| (name.to_owned(), names.to_vec());
        let found = [
            file("a", &["title", "rare"]),
            file("b", &["title"]),
            file("c", &["title"]),
        ];
        let mentions = select(&found, 2, 10);
        assert_eq!(mentions.files, ["a"]);
        assert_eq!(mentions.too_common, ["title"]);
        assert_eq!(select(&found, 3, 10).files, ["a", "b", "c"]);
        assert_eq!(select(&found, 3, 2).files, ["a"]);
    }
}
