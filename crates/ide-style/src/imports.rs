//! The files `@import`, `@use`, `@forward` and `meta.load-css` load.
//!
//! Sass looks next to the stylesheet first. What it does not find there
//! depends on the build: Shopware's Administration maps `~scss/`, and a
//! `theme.json` declares its own `~` aliases for the Storefront's theme
//! compiler.

use std::path::Path;

use swlsp_parser_scss::query;
use swlsp_parser_scss::syntax::{SCSS_AT_RULE, TK_AT_KEYWORD};
use swlsp_style::StyleArea;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, SyntaxToken, TextSize};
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
    let string = root
        .token_at_offset(TextSize::from(offset))
        .find_map(|token: SyntaxToken| query::string_at(&token.parent()?))?;
    // Not on the space in front of it, which belongs to the same node.
    let token = query::string_token(&string)?;
    if !token
        .text_range()
        .contains_inclusive(TextSize::from(offset))
    {
        return None;
    }
    let parent = string.parent()?;
    let is_import = parent.kind() == SCSS_AT_RULE
        && parent
            .child_token_of_kind(TK_AT_KEYWORD)
            .is_some_and(|keyword| {
                ["@import", "@use", "@forward"]
                    .iter()
                    .any(|name| eq_ignore_case(keyword.text(), name))
            });
    if !is_import && !query::string_in_function(&string, &["load-css"]) {
        return None;
    }
    query::string_value(&string).filter(|url| {
        !url.is_empty()
            && !url.contains("#{")
            // Another origin, or a module of Sass itself (`sass:math`).
            && !url.contains(':')
            && !url.starts_with("//")
    })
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
    let in_shopware = match StyleArea::of(path) {
        Some(StyleArea::Administration) => administration_file(project_root, path, name),
        _ => storefront_file(project_root, path, url, name),
    };
    in_shopware.or_else(|| package_file(project_root, &directory, name))
}

/// The aliases of the Administration's Vite configuration: `~scss/` for its
/// shared styles and `src/` for its sources.
fn administration_file(project_root: &str, path: &str, name: &str) -> Option<String> {
    let (alias, rest) = name.split_once('/')?;
    let below = match alias {
        "scss" => "Resources/app/administration/src/app/assets/scss",
        "src" => "Resources/app/administration/src",
        _ => return None,
    };
    core_directories(project_root, path, |(administration, _)| administration)
        .find_map(|core| stylesheet(&join(&core, below), rest))
}

/// The `resolve` aliases of the extension's own and the Storefront's
/// `theme.json`, then the load paths of Storefront component styles.
fn storefront_file(project_root: &str, path: &str, url: &str, name: &str) -> Option<String> {
    let resources = resources_directory(path);
    let cores: Vec<String> =
        core_directories(project_root, path, |(_, storefront)| storefront).collect();
    if url.starts_with('~') {
        return resources
            .into_iter()
            .chain(cores.iter().map(|core| join(core, "Resources")))
            .find_map(|resources| {
                let theme = std::fs::read(join(&resources, "theme.json")).ok()?;
                swlsp_theme::style_aliases(&String::from_utf8_lossy(&theme))
                    .into_iter()
                    .find_map(|(alias, target)| {
                        let rest = name.strip_prefix(&alias)?.strip_prefix('/')?;
                        stylesheet(&join(&resources, &target), rest)
                    })
            });
    }
    cores.iter().find_map(|core| {
        ["vendor", "src/scss"].iter().find_map(|load_path| {
            let directory = join(&join(core, "Resources/app/storefront"), load_path);
            stylesheet(&directory, name)
        })
    })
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

/// The `Resources` directory around `path`.
fn resources_directory(path: &str) -> Option<String> {
    std::iter::successors(Some(filepath::dir(path)), |directory| {
        let parent = filepath::dir(directory);
        (parent != *directory).then_some(parent)
    })
    .find(|directory| filepath::base(directory) == "Resources")
}

/// Where the Administration or Storefront can be: around `path` when it is a
/// file of it, or in the project.
fn core_directories(
    project_root: &str,
    path: &str,
    select: impl Fn((&'static str, &'static str)) -> &'static str,
) -> impl Iterator<Item = String> {
    let own = resources_directory(path)
        .map(|resources| filepath::dir(&resources))
        .filter(|bundle| {
            CORE_DIRECTORIES.iter().any(|directories| {
                filepath::to_slash(bundle).ends_with(&format!("/{}", select(*directories)))
            })
        });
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

fn join(directory: &str, path: &str) -> String {
    filepath::join(&[directory, &filepath::from_slash(path)])
}
