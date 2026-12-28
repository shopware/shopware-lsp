//! The classes an undefined class name most likely means.

use std::collections::{BTreeMap, BTreeSet};

use swlsp_php_semantic::{Document, Flags, Reference, Snapshot, SymbolKind};
use swlsp_suggestion::{Case, unique_closest_by};
use swlsp_textutil::{eq_ignore_case, lowercase};

/// What the author of an undefined class reference most likely meant.
pub(super) enum Suggestion {
    Typo(ClassTypo),
    /// The classes with exactly this name, fully qualified, that the file does
    /// not import. Not empty.
    Import(Vec<String>),
}

/// A correction for one undefined class reference.
pub(super) struct ClassTypo {
    /// Fully qualified, without a leading backslash.
    pub class: String,
    /// Whether the file already sees the class under its short name.
    pub visible: bool,
}

impl ClassTypo {
    /// The class as messages and fix titles name it.
    pub fn label(&self) -> &str {
        if self.visible {
            split(&self.class).1
        } else {
            &self.class
        }
    }
}

/// Lowercase spellings with the classes each can mean. A class can be
/// declared more than once, so the classes are sets.
type Spellings<'a> = BTreeMap<String, BTreeSet<&'a str>>;

/// Every class of the project. Listing them takes far longer than comparing
/// names, so the undefined references of a document share one list.
pub(super) struct Classes<'a> {
    snapshot: &'a Snapshot,
    entries: Vec<Entry<'a>>,
}

struct Entry<'a> {
    name: &'a str,
    /// The characters of the name, see [`characters`].
    characters: u32,
    class: &'a str,
    /// A `class_alias()` has the name of another class.
    synthetic: bool,
    is_trait: bool,
}

impl<'a> Classes<'a> {
    pub fn new(snapshot: &'a Snapshot) -> Self {
        let mut entries = Vec::new();
        snapshot.visit_global_class_views(|view| {
            let name = view.name();
            entries.push(Entry {
                name,
                characters: characters(name),
                class: view.fully_qualified().trim_matches('\\'),
                synthetic: view.flags().has(Flags::SYNTHETIC),
                is_trait: view.kind() == SymbolKind::Trait,
            });
        });
        Self { snapshot, entries }
    }

    /// Looks for the one close match of an undefined class. A name the source
    /// ties to a namespace (by an import or a qualified name) may be
    /// misspelled in its namespace or in its short name, not both. A bare
    /// name is compared with the classes the file sees first, and then with
    /// every class. A bare name that is right only lacks its import.
    pub fn suggest(
        &self,
        document: &Document,
        reference: &Reference,
        trait_use: bool,
    ) -> Option<Suggestion> {
        let target = reference.qualified_names().first()?.trim_matches('\\');
        let (namespace, short) = split(target);
        let imports = &document
            .scopes
            .get(reference.scope as usize)?
            .imports
            .classes;
        let bare = !reference.name.contains('\\')
            && !imports.contains_key(lowercase(&reference.name).as_str());

        let limit = edit_limit(short);
        let mask = characters(short);
        let mut namespaces = Spellings::new();
        let mut siblings = Spellings::new();
        let mut others = Spellings::new();
        for entry in &self.entries {
            // One edit replaces at most one character by another.
            if entry.name.len().abs_diff(short.len()) > limit
                || (entry.characters ^ mask).count_ones() as usize > 2 * limit
            {
                continue;
            }
            let owner = split(entry.class).0;
            if eq_ignore_case(entry.name, short) {
                add(&mut namespaces, owner, entry.class);
            } else if eq_ignore_case(owner, namespace) {
                add(&mut siblings, entry.name, entry.class);
            } else if bare && !entry.synthetic {
                add(&mut others, entry.name, entry.class);
            }
        }

        if !bare {
            let class = closest(namespace, &namespaces, edit_limit(namespace))
                .or_else(|| closest(short, &siblings, limit))?;
            return Some(Suggestion::Typo(ClassTypo {
                class,
                visible: false,
            }));
        }
        if !namespaces.is_empty() {
            let classes = self.importable(short, trait_use);
            return (!classes.is_empty()).then_some(Suggestion::Import(classes));
        }
        for (alias, target) in imports {
            if let Some(view) = self.snapshot.class_views(target).first() {
                let class = view.fully_qualified().trim_matches('\\');
                add(&mut siblings, alias, class);
            }
        }
        if let Some(class) = closest(short, &siblings, limit.min(1)) {
            let visible = siblings.contains_key(&lowercase(split(&class).1));
            return Some(Suggestion::Typo(ClassTypo { class, visible }));
        }
        for (name, classes) in siblings {
            others.entry(name).or_default().extend(classes);
        }
        closest(short, &others, limit).map(|class| {
            Suggestion::Typo(ClassTypo {
                class,
                visible: false,
            })
        })
    }

    /// The classes named `short`. Only a trait fits where a class uses a
    /// trait, and nowhere else.
    fn importable(&self, short: &str, trait_use: bool) -> Vec<String> {
        self.entries
            .iter()
            .filter(|entry| entry.is_trait == trait_use && eq_ignore_case(entry.name, short))
            .map(|entry| entry.class)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(str::to_owned)
            .collect()
    }
}

/// One bit per letter the name contains in either case, one for any digit
/// and one for anything else.
fn characters(name: &str) -> u32 {
    name.bytes().fold(0, |bits, byte| {
        bits | match byte {
            b'a'..=b'z' => 1 << (byte - b'a'),
            b'A'..=b'Z' => 1 << (byte - b'A'),
            b'0'..=b'9' => 1 << 26,
            _ => 1 << 27,
        }
    })
}

fn add<'a>(spellings: &mut Spellings<'a>, name: &str, class: &'a str) {
    spellings.entry(lowercase(name)).or_default().insert(class);
}

/// The class of the single closest spelling, unless that spelling can mean
/// several classes. Names that differ in a digit (`V6_6` and `V6_7`,
/// `Sha256` and `Sha512`) are different names, not misspellings.
fn closest(name: &str, spellings: &Spellings<'_>, limit: usize) -> Option<String> {
    let candidates: Vec<_> = spellings
        .iter()
        .filter(|(spelling, _)| digits(spelling).eq(digits(name)))
        .collect();
    let (_, classes) =
        unique_closest_by(name, &candidates, Case::AsciiInsensitive, limit, |entry| {
            entry.0.as_str()
        })?;
    match classes.iter().collect::<Vec<_>>().as_slice() {
        [class] => Some((**class).to_owned()),
        _ => None,
    }
}

/// A short class name is a small edit away from many others.
fn edit_limit(name: &str) -> usize {
    match name.len() {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    }
}

fn digits(name: &str) -> impl Iterator<Item = u8> + '_ {
    name.bytes().filter(u8::is_ascii_digit)
}

/// The namespace and the short name.
fn split(class: &str) -> (&str, &str) {
    class.rsplit_once('\\').unwrap_or(("", class))
}
