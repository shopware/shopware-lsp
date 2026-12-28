//! SCSS variable lookup shared by the providers: the indexed declarations and
//! usages, with those of the open document taken from its live tree.

use swlsp_store::Result;
use swlsp_style::{
    Callable, CallableKind, Index, ResolvedVariable, StyleArea, VariableOccurrence,
    VariableOccurrenceKind, VariableResolution, VariableTarget, is_module_file,
    normalize_variable_name, resolve_variables, shares_style_area,
};
use swlsp_syntax::SyntaxNode;

use crate::modules::{ModuleSource, Modules, is_same_file, touches};

/// The variables of one open stylesheet and the workspace behind it.
pub(crate) struct DocumentVariables<'a> {
    index: &'a Index,
    path: &'a str,
    pub resolution: VariableResolution,
    modules: Modules,
}

impl<'a> DocumentVariables<'a> {
    pub fn new(index: &'a Index, path: &'a str, root: &SyntaxNode) -> Self {
        Self {
            index,
            path,
            resolution: resolve_variables(path, root),
            modules: Modules::of(root),
        }
    }

    pub fn variable_at(&self, offset: u32) -> Option<&ResolvedVariable> {
        self.resolution
            .variables
            .iter()
            .find(|variable| touches(variable.occurrence.range, offset))
    }

    /// The module `target` is taken from, `None` for a local variable.
    pub fn source(&self, target: &VariableTarget) -> Option<ModuleSource> {
        match target {
            VariableTarget::Local(_) => None,
            VariableTarget::Global => Some(ModuleSource::Global),
            VariableTarget::Member { namespace } => Some(self.modules.source(Some(namespace))),
            VariableTarget::Configured { url } => Some(ModuleSource::Module(url.clone())),
        }
    }

    /// The declaration and the other occurrences of the local variable `target`.
    pub fn local(
        &self,
        target: &VariableTarget,
    ) -> (Vec<VariableOccurrence>, Vec<VariableOccurrence>) {
        self.resolution
            .variables
            .iter()
            .filter(|variable| variable.target == *target)
            .map(|variable| variable.occurrence.clone())
            .partition(|occurrence| occurrence.kind == VariableOccurrenceKind::LocalBinding)
    }

    /// The global declarations of `name` in stylesheets compiled with this
    /// one and in theme configurations, those of the open document first.
    pub fn declarations(&self, name: &str) -> Result<Vec<VariableOccurrence>> {
        let normalized = normalize_variable_name(name);
        let mut result = self.live(&normalized, true);
        result.extend(
            self.index
                .variable_declarations(name)?
                .into_iter()
                .filter(|declaration| self.is_visible(declaration)),
        );
        Ok(result)
    }

    /// The usages of the global variable `name` in stylesheets compiled with
    /// this one.
    pub fn usages(&self, name: &str) -> Result<Vec<VariableOccurrence>> {
        let normalized = normalize_variable_name(name);
        let mut result = self.live(&normalized, false);
        result.extend(
            self.index
                .variable_usages(name)?
                .into_iter()
                .filter(|usage| {
                    !is_same_file(&usage.file, self.path)
                        && shares_style_area(&usage.file, self.path)
                }),
        );
        Ok(result)
    }

    /// The functions called `name` in stylesheets compiled with this one.
    pub fn functions(&self, name: &str) -> Result<Vec<Callable>> {
        let mut result = self
            .index
            .callable_definitions(CallableKind::Function, name)?;
        result.retain(|function| shares_style_area(&function.file, self.path));
        Ok(result)
    }

    fn live(&self, normalized: &str, declares: bool) -> Vec<VariableOccurrence> {
        self.resolution
            .variables
            .iter()
            .filter(|variable| {
                variable.declares == declares
                    && normalize_variable_name(&variable.occurrence.name) == normalized
                    && !matches!(
                        self.source(&variable.target),
                        None | Some(ModuleSource::BuiltIn)
                    )
            })
            .map(|variable| variable.occurrence.clone())
            .collect()
    }

    /// The global declarations a variable can name behind `namespace`, those
    /// of the open document first. The one at `offset` is still being typed.
    pub fn available(
        &self,
        namespace: Option<&str>,
        offset: u32,
    ) -> Result<Vec<VariableOccurrence>> {
        let source = self.modules.source(namespace);
        if matches!(source, ModuleSource::UnknownModule | ModuleSource::BuiltIn) {
            return Ok(Vec::new());
        }
        let mut result: Vec<VariableOccurrence> = self
            .resolution
            .variables
            .iter()
            .map(|variable| &variable.occurrence)
            .filter(|occurrence| {
                source == ModuleSource::Global
                    && occurrence.kind == VariableOccurrenceKind::GlobalDeclaration
                    && !touches(occurrence.range, offset)
            })
            .cloned()
            .collect();
        result.extend(
            self.index
                .all_variable_declarations()?
                .into_iter()
                .filter(|declaration| self.is_visible(declaration)),
        );
        Ok(from_module(&source, result))
    }

    /// Whether the indexed `declaration` applies to the open document.
    fn is_visible(&self, declaration: &VariableOccurrence) -> bool {
        if declaration.kind == VariableOccurrenceKind::ThemeConfig {
            // Themes configure the Storefront.
            return StyleArea::of(self.path) != Some(StyleArea::Administration);
        }
        !is_same_file(&declaration.file, self.path)
            && shares_style_area(&declaration.file, self.path)
    }
}

/// The `declarations` in the module of `source`, or all of them when it has
/// none: it may forward the variables of other files.
pub(crate) fn from_module(
    source: &ModuleSource,
    mut declarations: Vec<VariableOccurrence>,
) -> Vec<VariableOccurrence> {
    if let ModuleSource::Module(url) = source
        && declarations
            .iter()
            .any(|declaration| is_module_file(&declaration.file, url))
    {
        declarations.retain(|declaration| is_module_file(&declaration.file, url));
    }
    declarations
}

/// The name in a value that is a single variable.
pub(crate) fn variable_name(value: &str) -> Option<&str> {
    let name = value.strip_prefix('$')?;
    (!name.is_empty()
        && normalize_variable_name(name)
            .chars()
            .all(|char| char == '-' || char.is_alphanumeric()))
    .then_some(name)
}
