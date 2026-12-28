//! What the names in a stylesheet stand for.

use std::collections::HashMap;
use std::sync::Arc;

use swlsp_ide::semantic::sort_tokens;
use swlsp_lsp::{
    Context, ProviderResult, SemanticToken, SemanticTokensProvider, SemanticTokensRequest,
};
use swlsp_lsp_protocol::{
    SEMANTIC_MODIFIER_DECLARATION, SEMANTIC_MODIFIER_DEFAULT_LIBRARY, SEMANTIC_MODIFIER_LOCAL,
    SEMANTIC_MODIFIER_THEME_CONFIG, SEMANTIC_TOKEN_FUNCTION, SEMANTIC_TOKEN_PARAMETER,
    SEMANTIC_TOKEN_VARIABLE,
};
use swlsp_style::{
    Call, CallableKind, Index, VariableOccurrenceKind, VariableTarget, is_native_function,
    normalize_variable_name,
};
use swlsp_uriutil::filepath;

use crate::callables::DocumentCallables;
use crate::modules::{ModuleSource, argument_name, is_package};
use crate::variables::{DocumentVariables, from_module};

pub struct ScssSymbolProvider {
    index: Option<Arc<Index>>,
    project_root: String,
}

impl ScssSymbolProvider {
    pub fn new(project_root: impl Into<String>, index: Option<Arc<Index>>) -> Self {
        Self {
            index,
            project_root: project_root.into(),
        }
    }
}

impl SemanticTokensProvider for ScssSymbolProvider {
    fn get_semantic_tokens(
        &self,
        ctx: &Context,
        request: &SemanticTokensRequest,
    ) -> ProviderResult<Vec<SemanticToken>> {
        let document = &request.document;
        let (Some(index), Some(root)) = (&self.index, document.root()) else {
            return Ok(Vec::new());
        };
        let Ok(path) = swlsp_uriutil::path(&document.uri) else {
            return Ok(Vec::new());
        };
        if !matches!(
            filepath::ext(&path).to_lowercase().as_str(),
            ".scss" | ".vue"
        ) {
            return Ok(Vec::new());
        }
        let mut result = Vec::new();
        self.variables(
            ctx,
            &DocumentVariables::new(index, &path, &root),
            &mut result,
        )?;
        self.callables(
            ctx,
            &path,
            &DocumentCallables::new(index, &path, &root),
            &mut result,
        )?;
        sort_tokens(&mut result);
        Ok(result)
    }
}

impl ScssSymbolProvider {
    fn variables(
        &self,
        ctx: &Context,
        variables: &DocumentVariables<'_>,
        result: &mut Vec<SemanticToken>,
    ) -> ProviderResult<()> {
        // By name and module.
        let mut shared: HashMap<(String, Option<String>), u32> = HashMap::new();
        for variable in &variables.resolution.variables {
            ctx.check()?;
            let (token_type, mut modifiers) = match &variable.target {
                VariableTarget::Local(id) if variables.resolution.locals[*id].is_parameter => {
                    (SEMANTIC_TOKEN_PARAMETER, 0)
                }
                VariableTarget::Local(_) => (SEMANTIC_TOKEN_VARIABLE, SEMANTIC_MODIFIER_LOCAL),
                target => {
                    let source = match variables.source(target) {
                        Some(source @ (ModuleSource::Global | ModuleSource::Module(_))) => source,
                        _ => continue,
                    };
                    let module = match &source {
                        ModuleSource::Module(url) => Some(url.clone()),
                        _ => None,
                    };
                    let name = &variable.occurrence.name;
                    let key = (normalize_variable_name(name), module);
                    let modifiers = match shared.get(&key) {
                        Some(modifiers) => *modifiers,
                        None => {
                            let modifiers = self.origin(variables, name, &source)?;
                            shared.insert(key, modifiers);
                            modifiers
                        }
                    };
                    // The grammar colors an ordinary variable.
                    if modifiers == 0 {
                        continue;
                    }
                    (SEMANTIC_TOKEN_VARIABLE, modifiers)
                }
            };
            if variable.declares {
                modifiers |= SEMANTIC_MODIFIER_DECLARATION;
            }
            result.push(SemanticToken {
                range: variable.occurrence.range.into(),
                token_type,
                modifiers,
            });
        }
        Ok(())
    }

    /// Whether the variable all stylesheets share is a theme field or comes
    /// from a package. Shops change the former, so that one is shown.
    fn origin(
        &self,
        variables: &DocumentVariables<'_>,
        name: &str,
        source: &ModuleSource,
    ) -> ProviderResult<u32> {
        let declarations = from_module(source, variables.declarations(name)?);
        let is_field = |kind| kind == VariableOccurrenceKind::ThemeConfig;
        Ok(if declarations.iter().any(|found| is_field(found.kind)) {
            SEMANTIC_MODIFIER_THEME_CONFIG
        } else if declarations
            .iter()
            .any(|found| is_package(&self.project_root, &found.file))
        {
            SEMANTIC_MODIFIER_DEFAULT_LIBRARY
        } else {
            0
        })
    }

    fn callables(
        &self,
        ctx: &Context,
        path: &str,
        callables: &DocumentCallables<'_>,
        result: &mut Vec<SemanticToken>,
    ) -> ProviderResult<()> {
        let origin = if is_package(&self.project_root, path) {
            SEMANTIC_MODIFIER_DEFAULT_LIBRARY
        } else {
            0
        };
        for definition in &callables.analysis.definitions {
            result.push(SemanticToken {
                range: definition.range.into(),
                token_type: SEMANTIC_TOKEN_FUNCTION,
                modifiers: SEMANTIC_MODIFIER_DECLARATION | origin,
            });
        }
        // By kind, name and namespace.
        let mut known: HashMap<(bool, String, Option<String>), Option<u32>> = HashMap::new();
        for call in &callables.analysis.calls {
            ctx.check()?;
            let key = (
                call.usage.kind == CallableKind::Mixin,
                normalize_variable_name(&call.usage.name),
                call.namespace.clone(),
            );
            let modifiers = match known.get(&key) {
                Some(modifiers) => *modifiers,
                None => {
                    let modifiers = self.callable_origin(callables, call)?;
                    known.insert(key, modifiers);
                    modifiers
                }
            };
            // CSS and Sass functions keep the color of the grammar.
            let Some(modifiers) = modifiers else {
                continue;
            };
            result.push(SemanticToken {
                range: call.usage.range.into(),
                token_type: SEMANTIC_TOKEN_FUNCTION,
                modifiers,
            });
            for argument in &call.arguments {
                let Some(name) = &argument.name else {
                    continue;
                };
                let mut range = argument_name(argument.range, name);
                range.start -= 1;
                result.push(SemanticToken {
                    range: range.into(),
                    token_type: SEMANTIC_TOKEN_PARAMETER,
                    modifiers: 0,
                });
            }
        }
        Ok(())
    }

    /// The modifiers of the mixin or function `call` names, `None` when no
    /// stylesheet certainly defines it.
    fn callable_origin(
        &self,
        callables: &DocumentCallables<'_>,
        call: &Call,
    ) -> ProviderResult<Option<u32>> {
        let kind = call.usage.kind;
        if kind == CallableKind::Function
            && is_native_function(&call.usage.name)
            && !callables.defines(kind, &call.usage.name)
        {
            return Ok(None);
        }
        let targets = callables.targets(call)?;
        if targets.is_empty() {
            return Ok(None);
        }
        let from_package = targets
            .iter()
            .any(|target| is_package(&self.project_root, &target.file));
        Ok(Some(if from_package {
            SEMANTIC_MODIFIER_DEFAULT_LIBRARY
        } else {
            0
        }))
    }
}
