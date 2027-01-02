//! Looking up the options of a bundle by the keys in a config file.

use crate::option::{ANY_KEY, ConfigOption, NodeKind};
use crate::parser::Root;

/// The options below one root key, one tree for each class that declares it.
#[derive(Clone, Debug, Default)]
pub struct Options(Vec<Root>);

/// An option and the root it belongs to.
#[derive(Clone, Copy, Debug)]
pub struct DeclaredOption<'a> {
    pub root: &'a Root,
    pub option: &'a ConfigOption,
}

/// Symfony accepts `my-option` for `my_option`.
pub fn same_key(left: &str, right: &str) -> bool {
    let normalized = |byte: u8| if byte == b'-' { b'_' } else { byte };
    left.bytes()
        .map(normalized)
        .eq(right.bytes().map(normalized))
}

impl Options {
    pub(crate) fn new(roots: Vec<Root>) -> Self {
        Self(roots)
    }

    /// The options that are deprecated, one per path.
    pub fn deprecated(&self) -> Vec<&ConfigOption> {
        let mut result: Vec<&ConfigOption> = Vec::new();
        for option in self.0.iter().flat_map(|root| root.options.iter()) {
            if option.deprecation.is_some() && !result.iter().any(|known| known.path == option.path)
            {
                result.push(option);
            }
        }
        result
    }

    /// The options to choose from below `parent` when none of them is `key`.
    /// `None` when the key is known, or when the bundle may accept more keys
    /// there than its tree shows.
    pub fn choices_instead_of(&self, parent: &[Option<String>], key: &str) -> Option<Vec<&str>> {
        let mut result = Vec::new();
        for root in &self.0 {
            let Some(found) = find_in(root, parent) else {
                continue;
            };
            let option = found.option;
            if found.step(Some(key)).is_some()
                || option.open
                || option.kind != NodeKind::Array
                || option.extra_keys.iter().any(|extra| same_key(extra, key))
            {
                return None;
            }
            result.extend(found.children().map(ConfigOption::name));
        }
        (!result.is_empty()).then_some(result)
    }

    /// The option that `keys` lead to, starting with the root. `None` stands
    /// for an item of a list.
    pub fn find(&self, keys: &[Option<String>]) -> Option<DeclaredOption<'_>> {
        self.0.iter().find_map(|root| find_in(root, keys))
    }
}

fn find_in<'a>(root: &'a Root, keys: &[Option<String>]) -> Option<DeclaredOption<'a>> {
    let (Some(name), keys) = keys.split_first()? else {
        return None;
    };
    let option = root
        .options
        .iter()
        .find(|option| matches!(&*option.path, [root] if same_key(root, name)))?;
    keys.iter()
        .try_fold(DeclaredOption { root, option }, |parent, key| {
            parent.step(key.as_deref())
        })
}

impl<'a> DeclaredOption<'a> {
    /// The file that declares the option.
    pub fn file(self) -> &'a str {
        self.option.file.as_deref().unwrap_or(&self.root.file)
    }

    fn with(self, option: &'a ConfigOption) -> Self {
        Self { option, ..self }
    }

    /// The options directly below, [`ANY_KEY`] included.
    fn below(self) -> impl Iterator<Item = &'a ConfigOption> {
        let parent = &self.option.path;
        self.root.options.iter().filter(move |child| {
            child
                .path
                .split_last()
                .is_some_and(|(_, path)| path == parent)
        })
    }

    /// The options directly below, without the entry of a map or list.
    pub fn children(self) -> impl Iterator<Item = &'a ConfigOption> {
        self.below().filter(|child| child.name() != ANY_KEY)
    }

    /// What each entry is when this is a map or list.
    pub fn entry(self) -> Option<Self> {
        self.below()
            .find(|child| child.name() == ANY_KEY)
            .map(|child| self.with(child))
    }

    fn step(self, key: Option<&str>) -> Option<Self> {
        let child = key.and_then(|key| {
            let named = |name: &str| !name.is_empty() && same_key(name, key);
            self.children()
                .find(|child| named(child.name()))
                .or_else(|| self.children().find(|child| named(&child.singular)))
        });
        child
            .map(|child| self.with(child))
            .or_else(|| self.entry())
            .or_else(|| self.shorthand()?.entry())
    }

    /// The map whose entries may stand directly below this option: Symfony
    /// lets `framework.rate_limiter` hold what belongs in its `limiters`, and
    /// likewise for other sections with nothing but `enabled` beside the map.
    fn shorthand(self) -> Option<Self> {
        let (toggles, others): (Vec<_>, Vec<_>) =
            self.below().partition(|child| child.name() == "enabled");
        match others[..] {
            [only] if !toggles.is_empty() && only.kind == NodeKind::Array => Some(self.with(only)),
            _ => None,
        }
    }
}
