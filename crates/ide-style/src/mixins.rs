//! Mixin lookup shared by the SCSS providers and inspections: the indexed
//! definitions and includes, with those of the open document taken from its
//! live tree.

use swlsp_store::Result;
use swlsp_style::{
    Index, MixinAnalysis, MixinDefinition, MixinInclude, MixinUsage, analyze_mixins,
    is_module_file, normalize_variable_name, shares_style_area,
};
use swlsp_syntax::SyntaxNode;

use crate::modules::{ModuleSource, Modules, is_same_file, touches};

/// The mixins of one open document and the workspace behind it.
pub(crate) struct DocumentMixins<'a> {
    index: &'a Index,
    path: &'a str,
    pub analysis: MixinAnalysis,
    modules: Modules,
}

impl<'a> DocumentMixins<'a> {
    pub fn new(index: &'a Index, path: &'a str, root: &SyntaxNode) -> Self {
        Self {
            index,
            path,
            analysis: analyze_mixins(path, root),
            modules: Modules::of(root),
        }
    }

    fn is_open(&self, file: &str) -> bool {
        is_same_file(file, self.path)
    }

    pub fn include_at(&self, offset: u32) -> Option<&MixinInclude> {
        self.analysis
            .includes
            .iter()
            .find(|include| touches(include.usage.range, offset))
    }

    pub fn definition_at(&self, offset: u32) -> Option<&MixinDefinition> {
        self.analysis
            .definitions
            .iter()
            .find(|definition| touches(definition.range, offset))
    }

    pub fn source(&self, include: &MixinInclude) -> ModuleSource {
        self.modules.source(include.namespace.as_deref())
    }

    /// Whether `@use … as *` puts the members of a module, which may rename
    /// what it forwards, into the global scope.
    pub fn uses_global_module(&self) -> bool {
        self.modules.has_global()
    }

    /// Every definition of `name` in the workspace.
    pub fn definitions(&self, name: &str) -> Result<Vec<MixinDefinition>> {
        let normalized = normalize_variable_name(name);
        let mut result: Vec<MixinDefinition> = self
            .analysis
            .definitions
            .iter()
            .filter(|definition| normalize_variable_name(&definition.name) == normalized)
            .cloned()
            .collect();
        result.extend(
            self.index
                .mixin_definitions(name)?
                .into_iter()
                .filter(|definition| !self.is_open(&definition.file)),
        );
        Ok(result)
    }

    /// The mixins an include can name behind `namespace`, those of the open
    /// document first.
    pub fn available(&self, namespace: Option<&str>) -> Result<Vec<MixinDefinition>> {
        let source = self.modules.source(namespace);
        if matches!(source, ModuleSource::UnknownModule | ModuleSource::BuiltIn) {
            return Ok(Vec::new());
        }
        let mut result = self.analysis.definitions.clone();
        result.extend(
            self.index
                .all_mixin_definitions()?
                .into_iter()
                .filter(|definition| {
                    !self.is_open(&definition.file)
                        && shares_style_area(&definition.file, self.path)
                }),
        );
        if let ModuleSource::Module(url) = &source
            && result
                .iter()
                .any(|definition| is_module_file(&definition.file, url))
        {
            // Otherwise the module only forwards mixins of other files.
            result.retain(|definition| is_module_file(&definition.file, url));
        }
        Ok(result)
    }

    /// The includes of `name` in stylesheets compiled with this one.
    pub fn usages(&self, name: &str) -> Result<Vec<MixinUsage>> {
        let normalized = normalize_variable_name(name);
        let mut result: Vec<MixinUsage> = self
            .analysis
            .includes
            .iter()
            .filter(|include| {
                normalize_variable_name(&include.usage.name) == normalized
                    && self.source(include) != ModuleSource::BuiltIn
            })
            .map(|include| include.usage.clone())
            .collect();
        result.extend(self.index.mixin_usages(name)?.into_iter().filter(|usage| {
            !self.is_open(&usage.file) && shares_style_area(&usage.file, self.path)
        }));
        Ok(result)
    }

    /// The definitions `include` can resolve to.
    pub fn candidates(
        &self,
        include: &MixinInclude,
        definitions: &[MixinDefinition],
    ) -> Vec<MixinDefinition> {
        let source = self.source(include);
        definitions
            .iter()
            .filter(|definition| shares_style_area(&definition.file, self.path))
            .filter(|definition| match &source {
                ModuleSource::Global => true,
                ModuleSource::Module(url) => is_module_file(&definition.file, url),
                ModuleSource::UnknownModule | ModuleSource::BuiltIn => false,
            })
            .cloned()
            .collect()
    }
}
