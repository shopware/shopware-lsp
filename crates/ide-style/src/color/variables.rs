//! The color an SCSS variable stands for.

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;
use swlsp_lsp_protocol::Color;
use swlsp_store::Result;
use swlsp_style::{
    ResolvedVariable, VariableOccurrence, VariableOccurrenceKind, VariableTarget,
    normalize_variable_name,
};
use swlsp_uriutil::filepath;

use super::parse_color;
use crate::imports::{is_storefront_file, theme_file};
use crate::modules::{ModuleSource, is_same_file};
use crate::variables::{DocumentVariables, from_module, variable_name};

/// How many variables a value is followed through.
const MAX_ALIASES: usize = 10;

/// The colors of the variables one open stylesheet uses.
pub(super) struct VariableColors<'a> {
    variables: &'a DocumentVariables<'a>,
    path: &'a str,
    theme: Option<String>,
    /// Whether the theme builds on no other theme than the Storefront.
    is_independent: bool,
    /// By module and normalized name.
    globals: HashMap<(ModuleSource, String), Option<Color>>,
}

impl<'a> VariableColors<'a> {
    pub fn new(variables: &'a DocumentVariables<'a>, path: &'a str) -> Self {
        let theme = theme_file(path);
        Self {
            variables,
            path,
            is_independent: theme.as_deref().is_some_and(is_independent_theme),
            theme,
            globals: HashMap::new(),
        }
    }

    /// The color `variable` has, `None` when it is none, when only Sass can
    /// compute it, or when its declarations disagree.
    pub fn color(&mut self, variable: &ResolvedVariable) -> Result<Option<Color>> {
        self.resolve(variable, 0)
    }

    fn resolve(&mut self, variable: &ResolvedVariable, depth: usize) -> Result<Option<Color>> {
        if depth > MAX_ALIASES {
            return Ok(None);
        }
        match self.variables.source(&variable.target) {
            None => self.local(&variable.target, depth),
            Some(source) => self.global(source, &variable.occurrence.name, depth),
        }
    }

    fn local(&mut self, target: &VariableTarget, depth: usize) -> Result<Option<Color>> {
        let VariableTarget::Local(index) = target else {
            return Ok(None);
        };
        let resolution = &self.variables.resolution;
        // The caller decides the value of a parameter.
        if resolution
            .locals
            .get(*index)
            .is_none_or(|local| local.is_parameter)
        {
            return Ok(None);
        }
        let mut colors = Vec::new();
        for (position, binding) in resolution.variables.iter().enumerate() {
            if binding.target != *target
                || binding.occurrence.kind != VariableOccurrenceKind::LocalBinding
            {
                continue;
            }
            let value = &binding.occurrence.value;
            colors.push(match variable_name(value) {
                // The value may name another local variable, so follow the
                // variable written there instead of its name.
                Some(_) => match resolution.variables.get(position + 1) {
                    Some(alias) => self.resolve(alias, depth + 1)?,
                    None => None,
                },
                None => parse_color(value),
            });
        }
        Ok(common(colors))
    }

    fn global(&mut self, source: ModuleSource, name: &str, depth: usize) -> Result<Option<Color>> {
        if depth > MAX_ALIASES || source == ModuleSource::BuiltIn {
            return Ok(None);
        }
        let key = (source, normalize_variable_name(name));
        if let Some(color) = self.globals.get(&key) {
            return Ok(*color);
        }
        let declarations = from_module(&key.0, self.variables.declarations(name)?);
        let mut colors = Vec::new();
        for value in self.closest(&declarations) {
            colors.push(match variable_name(value) {
                Some(alias) => self.global(ModuleSource::Global, alias, depth + 1)?,
                None => parse_color(value),
            });
        }
        let color = common(colors);
        self.globals.insert(key, color);
        Ok(color)
    }

    /// The values of the declarations closest to the open file: its own,
    /// those of its theme, or those of the whole project.
    fn closest<'d>(&self, declarations: &'d [VariableOccurrence]) -> Vec<&'d str> {
        // Bootstrap only has defaults: they don't count for what the
        // Storefront around that copy of it sets.
        let is_overridden = |declaration: &VariableOccurrence| {
            is_bootstrap(&declaration.file)
                && declarations.iter().any(|other| {
                    !is_bootstrap(&other.file)
                        && theme_file(&other.file) == theme_file(&declaration.file)
                })
        };
        let distance = |declaration: &VariableOccurrence| {
            if is_same_file(&declaration.file, self.path) {
                0
            } else if self.theme.is_some() && theme_file(&declaration.file) == self.theme {
                1
            } else {
                2
            }
        };
        let candidates: Vec<(u8, &str)> = declarations
            .iter()
            .filter(|declaration| {
                !is_overridden(declaration) && !self.is_other_theme(&declaration.file)
            })
            .map(|declaration| (distance(declaration), declaration.value.as_str()))
            .collect();
        let closest = candidates.iter().map(|(distance, _)| *distance).min();
        candidates
            .into_iter()
            .filter(|(distance, _)| Some(*distance) == closest)
            .map(|(_, value)| value)
            .collect()
    }

    /// Whether `file` belongs to a theme that is never compiled together with
    /// the one of the open file.
    fn is_other_theme(&self, file: &str) -> bool {
        self.is_independent
            && !is_storefront_file(file)
            && theme_file(file)
                .is_some_and(|theme| Some(&theme) != self.theme.as_ref() && is_file(&theme))
    }
}

/// Whether the `theme.json` at `path` takes styles and fields from no theme but
/// the Storefront.
fn is_independent_theme(path: &str) -> bool {
    let Some(theme) = std::fs::read(path)
        .ok()
        .and_then(|source| serde_json::from_slice::<Value>(&source).ok())
    else {
        return false;
    };
    ["style", "configInheritance"]
        .iter()
        .filter_map(|key| theme.get(key)?.as_array())
        .flatten()
        .filter_map(|entry| entry.as_str()?.strip_prefix('@'))
        .all(|name| matches!(name, "Storefront" | "StorefrontBootstrap" | "Plugins"))
}

fn is_file(path: &str) -> bool {
    Path::new(path).is_file()
}

fn is_bootstrap(file: &str) -> bool {
    filepath::to_slash(file).contains("/app/storefront/vendor/")
}

/// The color all declarations agree on.
fn common(colors: Vec<Option<Color>>) -> Option<Color> {
    let mut colors = colors.into_iter();
    let first = colors.next()??;
    colors.all(|color| color == Some(first)).then_some(first)
}
