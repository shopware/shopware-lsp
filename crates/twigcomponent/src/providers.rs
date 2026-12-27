//! Narrow dependency traits that decouple `swlsp-twigcomponent` from
//! `swlsp-twig` and `swlsp-symfony`.

use swlsp_php_types::Type;
use swlsp_store::Result;
use swlsp_syntax::{SyntaxNode, TextRange};

/// A block declared inside an indexed Twig template.
#[derive(Debug, Clone, Default)]
pub struct TemplateBlockInfo {
    pub name: String,
    pub line: i64,
}

/// Minimal template metadata needed to resolve component templates and blocks.
#[derive(Debug, Clone, Default)]
pub struct TemplateFileInfo {
    pub path: String,
    pub blocks: Vec<TemplateBlockInfo>,
}

/// Template lookup contract implemented by the workspace Twig index.
pub trait TemplateProvider: Send + Sync {
    fn revision(&self) -> u64;
    fn template_catalog_revision(&self) -> u64;
    fn shopware_component_bundles(&self) -> Result<Vec<(String, String)>>;
    fn template_files_by_rel_path(&self, rel_path: &str) -> Result<Vec<TemplateFileInfo>>;
    fn template_names(&self, path: &str) -> Vec<String>;
    fn all_template_files(&self) -> Result<Vec<String>>;
}

/// Component declaration extracted from Symfony's compiled container.
#[derive(Debug, Clone, Default)]
pub struct CompiledComponent {
    pub name: String,
    pub class: String,
    pub template: String,
    pub template_from_method: String,
    pub path: String,
    pub name_range: TextRange,
    pub class_range: TextRange,
    pub template_range: TextRange,
}

/// Tagged Symfony service metadata used to discover component services.
#[derive(Debug, Clone, Default)]
pub struct TaggedService {
    pub id: String,
    pub class: String,
    pub path: String,
}

/// Service-container lookup contract implemented by the workspace Symfony index.
pub trait ServiceProvider: Send + Sync {
    fn revision(&self) -> u64;
    fn compiled_twig_components(&self) -> Vec<CompiledComponent>;
    fn services_by_tag(&self, tag: &str) -> Result<Vec<TaggedService>>;
}

/// Twig expression type lookup used when checking component prop argument types.
pub trait ExpressionTypeResolver {
    fn expression_type(&self, path: &str, root: &SyntaxNode, expr: Option<&SyntaxNode>) -> Type;
    fn name_type_at(&self, path: &str, root: &SyntaxNode, anchor: &SyntaxNode, name: &str) -> Type;
}
