//! What the deprecated texts of an open `theme.json` become: read by the
//! inspection that reports them and by its fix.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use swlsp_lsp::TextDocument;
use swlsp_shopware::SupportedVersions;
use swlsp_theme::{ThemeConfigIndexer, ThemePlaces, ThemeTexts, config_inheritance, theme_texts};
use swlsp_uriutil::filepath;

/// The themes a `theme.json` can inherit its fields from.
#[derive(Clone)]
pub struct Themes {
    pub index: Arc<ThemeConfigIndexer>,
    pub versions: SupportedVersions,
}

/// The texts of one theme.
pub(crate) struct Texts {
    /// The directory with its `Resources`.
    pub directory: String,
    /// `None` when the keys of the snippets are not certain: the theme's
    /// technical name or a theme it inherits from is unknown.
    pub name: Option<String>,
    pub texts: ThemeTexts,
}

impl Themes {
    /// The deprecated texts of `document`, when it is a `theme.json` and
    /// every Shopware version its theme supports reads snippets instead.
    pub(crate) fn texts(&self, document: &TextDocument) -> Option<Texts> {
        if !self.applies(document) {
            return None;
        }
        let path = filepath::clean(&swlsp_uriutil::path(&document.uri).ok()?);
        let directory = theme_directory(&path)?;
        let name = swlsp_systemconfig::extension_name(Path::new(&directory));
        let mut chain = Chain {
            themes: self.known_themes(),
            visited: name.iter().cloned().collect(),
            places: ThemePlaces::default(),
            complete: true,
        };
        chain.add_parents(document.source());
        let texts = theme_texts(
            document.source(),
            name.as_deref().unwrap_or_default(),
            &chain.places,
        )?;
        Some(Texts {
            directory,
            name: name.filter(|_| chain.complete),
            texts,
        })
    }

    /// Whether `document` can have texts to report.
    pub(crate) fn applies(&self, document: &TextDocument) -> bool {
        document.uri.ends_with("/Resources/theme.json")
            // The first version whose theme manager looks for snippets.
            && self
                .versions
                .minimum_for_uri(&document.uri)
                .at_least(6, 7, 1)
    }

    /// The files of all themes with fields.
    fn known_themes(&self) -> BTreeSet<String> {
        self.index
            .all_theme_config_fields()
            .map(|fields| fields.iter().map(|field| field.path.clone()).collect())
            .unwrap_or_default()
    }
}

struct Chain {
    themes: BTreeSet<String>,
    visited: Vec<String>,
    places: ThemePlaces,
    /// Whether every theme in the chain was found.
    complete: bool,
}

impl Chain {
    /// Adds the fields of the themes `source` inherits from, each after its
    /// own parents.
    fn add_parents(&mut self, source: &str) {
        for name in config_inheritance(source) {
            // No theme has a path for a name (`@Storefront/Storefront`), so
            // Shopware skips it.
            if self.visited.contains(&name) || name.contains('/') {
                continue;
            }
            self.visited.push(name.clone());
            let theme = self
                .themes
                .iter()
                .find(|path| is_theme(path, &name))
                .and_then(|path| std::fs::read_to_string(path).ok());
            match theme {
                Some(theme) => {
                    if name != STOREFRONT {
                        self.add_parents(&theme);
                    }
                    self.places.extend(&theme);
                }
                None if name == STOREFRONT => self.places.extend_storefront(),
                None => self.complete = false,
            }
        }
    }
}

const STOREFRONT: &str = "Storefront";

fn is_theme(path: &str, name: &str) -> bool {
    if name == STOREFRONT {
        return filepath::to_slash(path)
            .to_lowercase()
            .ends_with("/storefront/resources/theme.json");
    }
    theme_directory(path).is_some_and(|directory| {
        swlsp_systemconfig::extension_name(Path::new(&directory)).as_deref() == Some(name)
    })
}

/// The directory with the `Resources` that hold the `theme.json` at `path`.
fn theme_directory(path: &str) -> Option<String> {
    let resources = filepath::dir(path);
    (filepath::base(&resources) == "Resources").then(|| filepath::dir(&resources))
}
