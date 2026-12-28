//! The color an SCSS variable stands for.

use std::collections::HashMap;
use std::path::Path;

use swlsp_lsp_protocol::Color;
use swlsp_store::Result;
use swlsp_style::{
    ResolvedVariable, VariableOccurrence, VariableOccurrenceKind, VariableTarget,
    normalize_variable_name,
};
use swlsp_uriutil::filepath;

use super::value::{Expression, Value};
use crate::imports::{is_storefront_file, theme_file};
use crate::modules::{ModuleSource, is_same_file};
use crate::variables::{DocumentVariables, from_module};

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
    globals: HashMap<(ModuleSource, String), Option<Value>>,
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

    /// The color `variable` has, `None` when it is none, when it takes more of
    /// Sass to compute it, or when its declarations disagree.
    pub fn color(&mut self, variable: &ResolvedVariable) -> Result<Option<Color>> {
        Ok(self.resolve(variable, 0)?.and_then(Value::color))
    }

    fn resolve(&mut self, variable: &ResolvedVariable, depth: usize) -> Result<Option<Value>> {
        if depth > MAX_ALIASES {
            return Ok(None);
        }
        match self.variables.source(&variable.target) {
            None => self.local(&variable.target, depth),
            Some(source) => self.global(source, &variable.occurrence.name, depth),
        }
    }

    fn local(&mut self, target: &VariableTarget, depth: usize) -> Result<Option<Value>> {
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
        let mut values = Vec::new();
        for (position, binding) in resolution.variables.iter().enumerate() {
            if binding.target != *target
                || binding.occurrence.kind != VariableOccurrenceKind::LocalBinding
            {
                continue;
            }
            // The value may name another local variable, so follow the
            // variables written there instead of their names.
            let mut written = resolution.variables[position + 1..].iter();
            values.push(self.evaluate(&binding.occurrence.value, |colors, name| {
                match written.next() {
                    Some(variable) if variable.occurrence.name == name => {
                        colors.resolve(variable, depth + 1)
                    }
                    _ => Ok(None),
                }
            })?);
        }
        Ok(common(values))
    }

    fn global(&mut self, source: ModuleSource, name: &str, depth: usize) -> Result<Option<Value>> {
        if depth > MAX_ALIASES || source == ModuleSource::BuiltIn {
            return Ok(None);
        }
        let key = (source, normalize_variable_name(name));
        if let Some(value) = self.globals.get(&key) {
            return Ok(*value);
        }
        let declarations = from_module(&key.0, self.variables.declarations(name)?);
        let mut values = Vec::new();
        for value in self.closest(&declarations) {
            values.push(self.evaluate(value, |colors, name| {
                colors.global(ModuleSource::Global, name, depth + 1)
            })?);
        }
        let value = common(values);
        self.globals.insert(key, value);
        Ok(value)
    }

    /// What the text of a value stands for. `variable` looks up those in it,
    /// in source order.
    fn evaluate(
        &mut self,
        text: &str,
        mut variable: impl FnMut(&mut Self, &str) -> Result<Option<Value>>,
    ) -> Result<Option<Value>> {
        let Some(expression) = Expression::parse(text) else {
            return Ok(None);
        };
        for function in expression.functions() {
            if self.is_own_function(function)? {
                return Ok(None);
            }
        }
        let mut values = Vec::new();
        for name in expression.variables() {
            let Some(value) = variable(self, name)? else {
                return Ok(None);
            };
            values.push(value);
        }
        Ok(expression.evaluate(&mut values.into_iter()))
    }

    /// Whether the project defines the function `name` itself, which then
    /// need not do what the one of Sass or Bootstrap does.
    fn is_own_function(&self, name: &str) -> Result<bool> {
        Ok(self.variables.functions(name)?.iter().any(|function| {
            !filepath::to_slash(&function.file).ends_with("/bootstrap/scss/_functions.scss")
        }))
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
        .and_then(|source| serde_json::from_slice::<serde_json::Value>(&source).ok())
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

/// The value all declarations agree on.
fn common(values: Vec<Option<Value>>) -> Option<Value> {
    let mut values = values.into_iter();
    let first = values.next()??;
    values.all(|value| value == Some(first)).then_some(first)
}
