//! The files `@import`, `@use`, `@forward` and `meta.load-css` load.
//!
//! Sass looks next to the stylesheet first. What it does not find there
//! depends on the build: Shopware's Administration maps `~scss/`, and a
//! `theme.json` declares its own `~` aliases for the Storefront's theme
//! compiler.

use std::path::Path;

use swlsp_parser_scss::query;
use swlsp_parser_scss::syntax::{SCSS_STRING, TK_COMMA, TK_SEMICOLON};
use swlsp_style::StyleArea;
use swlsp_syntax::{SyntaxNode, SyntaxToken, TextSize};
use swlsp_textutil::eq_ignore_case;
use swlsp_uriutil::filepath;

/// Where a Shopware project can have its Administration or Storefront, below
/// its root.
const CORE_DIRECTORIES: [(&str, &str); 3] = [
    ("src/Administration", "src/Storefront"),
    (
        "vendor/shopware/administration",
        "vendor/shopware/storefront",
    ),
    (
        "vendor/shopware/platform/src/Administration",
        "vendor/shopware/platform/src/Storefront",
    ),
];

/// The URL of the import at `offset`.
pub(crate) fn import_at(root: &SyntaxNode, offset: u32) -> Option<String> {
    file_url(&import_string_at(root, offset)?.0)
}

/// The string of the import at `offset`, with its token.
pub(crate) fn import_string_at(
    root: &SyntaxNode,
    offset: u32,
) -> Option<(SyntaxNode, SyntaxToken)> {
    let string = root
        .token_at_offset(TextSize::from(offset))
        .find_map(|token: SyntaxToken| query::string_at(&token.parent()?))?;
    // Not on the space in front of it, which belongs to the same node.
    let token = query::string_token(&string)?;
    (token
        .text_range()
        .contains_inclusive(TextSize::from(offset))
        && query::is_import_url(&string))
    .then_some((string, token))
}

/// The URL in `string` when it names a file that can be looked up.
fn file_url(string: &SyntaxNode) -> Option<String> {
    query::string_value(string).filter(|url| {
        !url.is_empty()
            && !url.contains("#{")
            // Another origin, or a module of Sass itself (`sass:math`).
            && !url.contains(':')
            && !url.starts_with('/')
    })
}

/// The URLs Sass has to find a stylesheet for, each with its string.
pub(crate) fn loaded_urls(root: &SyntaxNode) -> Vec<(SyntaxToken, String)> {
    query::nodes(root, &[SCSS_STRING])
        .into_iter()
        .filter(|string| query::is_import_url(string) && !stays_css_import(string))
        .filter_map(|string| Some((query::string_token(&string)?, file_url(&string)?)))
        .collect()
}

/// Whether Sass writes the `@import` of `string` to the CSS instead of
/// loading a file: one of a `.css` file or with a media query.
fn stays_css_import(string: &SyntaxNode) -> bool {
    let Some(keyword) = query::import_keyword(string) else {
        return false;
    };
    if !eq_ignore_case(keyword.text(), "@import") {
        return false;
    }
    let next = std::iter::successors(string.next_sibling_or_token(), |element| {
        element.next_sibling_or_token()
    })
    .find(|element| !element.kind().is_trivia());
    query::string_value(string).is_some_and(|url| url.ends_with(".css"))
        || next.is_some_and(|next| !matches!(next.kind(), TK_COMMA | TK_SEMICOLON))
}

/// Whether the build certainly fails to find `url`, which does not resolve.
///
/// A URL can lead to a place that is not known here, such as a package that
/// is not installed. So where it is not relative, a directory it can start
/// from must at least contain the first directory it names.
pub(crate) fn is_missing(project_root: &str, path: &str, url: &str) -> bool {
    let directory = filepath::dir(path);
    if url.starts_with('.') {
        // Generated and installed files may not be there yet.
        let generated = url.split('/').any(|part| {
            matches!(
                part,
                "node_modules" | "vendor" | "dist" | "build" | "public"
            )
        });
        return !generated || Path::new(&filepath::dir(&join(&directory, url))).is_dir();
    }
    let Some(area) = StyleArea::of(path) else {
        return false;
    };
    let aliased = aliases(project_root, path).iter().any(|alias| {
        alias
            .below(url)
            .is_some_and(|rest| contains_first_directory(&alias.directory, rest))
    });
    if aliased || url.starts_with('~') {
        return aliased;
    }
    // The Administration also finds the main stylesheet of a package.
    (url.contains('/') || area == StyleArea::Storefront)
        && contains_first_directory(&directory, url)
}

fn contains_first_directory(directory: &str, url: &str) -> bool {
    let first = url.split_once('/').map_or("", |(first, _)| first);
    Path::new(&join(directory, first)).is_dir()
}

/// The file `url` loads in the stylesheet at `path`.
pub(crate) fn resolve_import(project_root: &str, path: &str, url: &str) -> Option<String> {
    let directory = filepath::dir(path);
    if !url.starts_with('~')
        && let Some(file) = stylesheet(&directory, url)
    {
        return Some(file);
    }
    let name = url.strip_prefix('~').unwrap_or(url);
    let aliased = aliases(project_root, path)
        .iter()
        .find_map(|alias| stylesheet(&alias.directory, alias.below(url)?));
    aliased
        .or_else(|| {
            if url.starts_with('~') {
                return None;
            }
            load_paths(project_root, path)
                .iter()
                .find_map(|load_path| stylesheet(load_path, name))
        })
        .or_else(|| package_file(project_root, &directory, name))
}

/// A first part of a URL that stands for a directory.
pub(crate) struct Alias {
    /// `~scss`, or `src` without a tilde.
    pub name: String,
    pub directory: String,
}

impl Alias {
    /// The rest of `url` when it starts with this alias.
    fn below<'a>(&self, url: &'a str) -> Option<&'a str> {
        url.strip_prefix(&self.name)?.strip_prefix('/')
    }
}

/// The aliases the build of the stylesheet at `path` knows.
///
/// In the Administration, its Vite configuration has `~scss/` for the shared
/// styles and `src/` for the sources. In the Storefront, they are the
/// `resolve` entries in the `theme.json` of the extension and the Storefront.
pub(crate) fn aliases(project_root: &str, path: &str) -> Vec<Alias> {
    if StyleArea::of(path) == Some(StyleArea::Administration) {
        const SOURCES: &str = "Resources/app/administration/src";
        return core_directories(project_root, path, |(administration, _)| administration)
            .flat_map(|core| {
                let sources = join(&core, SOURCES);
                let shared = join(&sources, "app/assets/scss");
                [
                    ("~scss", shared),
                    ("src", sources.clone()),
                    ("~src", sources),
                ]
            })
            .map(|(name, directory)| Alias {
                name: name.to_owned(),
                directory,
            })
            .collect();
    }
    let cores = core_directories(project_root, path, |(_, storefront)| storefront);
    let mut result = Vec::new();
    for resources in resources_directory(path)
        .into_iter()
        .chain(cores.map(|core| join(&core, "Resources")))
    {
        let Ok(theme) = std::fs::read(join(&resources, "theme.json")) else {
            continue;
        };
        for (alias, target) in swlsp_theme::style_aliases(&String::from_utf8_lossy(&theme)) {
            result.push(Alias {
                name: format!("~{alias}"),
                directory: join(&resources, &target),
            });
        }
    }
    result
}

/// The directories in which the next part of a URL starting with `prefix`,
/// which is empty or ends with a slash, is looked up.
pub(crate) fn search_directories(project_root: &str, path: &str, prefix: &str) -> Vec<String> {
    let mut result = Vec::new();
    if !prefix.starts_with('~') {
        result.push(join(&filepath::dir(path), prefix));
    }
    result.extend(
        aliases(project_root, path)
            .iter()
            .filter_map(|alias| Some(join(&alias.directory, alias.below(prefix)?))),
    );
    // Offered once a directory of them is typed: they hold whole libraries.
    if !prefix.is_empty() && !prefix.starts_with(['.', '~']) {
        result.extend(
            load_paths(project_root, path)
                .iter()
                .map(|load_path| join(load_path, prefix)),
        );
    }
    result
}

/// Where Storefront component styles find what is not next to them.
pub(crate) fn load_paths(project_root: &str, path: &str) -> Vec<String> {
    if StyleArea::of(path) == Some(StyleArea::Administration) {
        return Vec::new();
    }
    core_directories(project_root, path, |(_, storefront)| storefront)
        .flat_map(|core| {
            ["vendor", "src/scss"]
                .map(|load_path| join(&join(&core, "Resources/app/storefront"), load_path))
        })
        .collect()
}

/// A stylesheet of an npm package, from the closest `node_modules` up to the
/// project root.
fn package_file(project_root: &str, directory: &str, name: &str) -> Option<String> {
    let mut current = directory.to_owned();
    loop {
        if let Some(file) = stylesheet(&join(&current, "node_modules"), name) {
            return Some(file);
        }
        let parent = filepath::dir(&current);
        if parent == current || filepath::same_path(&current, project_root) {
            return None;
        }
        current = parent;
    }
}

/// The `theme.json` of the extension `path` belongs to, which may not exist.
pub(crate) fn theme_file(path: &str) -> Option<String> {
    Some(join(&resources_directory(path)?, "theme.json"))
}

/// The `Resources` directory around `path`.
pub(crate) fn resources_directory(path: &str) -> Option<String> {
    std::iter::successors(Some(filepath::dir(path)), |directory| {
        let parent = filepath::dir(directory);
        (parent != *directory).then_some(parent)
    })
    .find(|directory| filepath::base(directory) == "Resources")
}

/// The directory of Shopware's Administration or Storefront when `path` is a
/// file of it.
fn core_bundle(
    path: &str,
    select: impl Fn((&'static str, &'static str)) -> &'static str,
) -> Option<String> {
    let bundle = filepath::dir(&resources_directory(path)?);
    CORE_DIRECTORIES
        .iter()
        .any(|directories| {
            filepath::to_slash(&bundle).ends_with(&format!("/{}", select(*directories)))
        })
        .then_some(bundle)
}

/// Whether `path` is a file of Shopware's Storefront.
pub(crate) fn is_storefront_file(path: &str) -> bool {
    core_bundle(path, |(_, storefront)| storefront).is_some()
}

/// Where the Administration or Storefront can be: around `path` when it is a
/// file of it, or in the project.
fn core_directories(
    project_root: &str,
    path: &str,
    select: impl Fn((&'static str, &'static str)) -> &'static str,
) -> impl Iterator<Item = String> {
    let own = core_bundle(path, &select);
    own.into_iter()
        .chain(CORE_DIRECTORIES.map(|directories| join(project_root, select(directories))))
}

/// The stylesheet Sass loads for `url` below `directory`: the file itself or
/// its partial, with or without an extension, or the index of a directory.
fn stylesheet(directory: &str, url: &str) -> Option<String> {
    let target = join(directory, url);
    let parent = filepath::dir(&target);
    let name = filepath::base(&target);
    let mut names = Vec::new();
    if matches!(filepath::ext(&name), ".scss" | ".sass" | ".css") {
        names.extend([name.clone(), format!("_{name}")]);
    }
    for extension in ["scss", "sass", "css"] {
        names.extend([
            format!("{name}.{extension}"),
            format!("_{name}.{extension}"),
        ]);
    }
    let indexes = ["_index.scss", "index.scss", "_index.sass", "index.sass"];
    names
        .iter()
        .map(|name| join(&parent, name))
        .chain(indexes.iter().map(|index| join(&target, index)))
        .find(|file| Path::new(file).is_file())
}

pub(crate) fn join(directory: &str, path: &str) -> String {
    filepath::join(&[directory, &filepath::from_slash(path)])
}
