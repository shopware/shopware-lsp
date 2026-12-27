//! Completion of keys and values in direct include and embed argument maps.

use std::collections::HashMap;
use std::sync::Arc;

use swlsp_lsp::{CompletionProvider, CompletionRequest, Context};
use swlsp_lsp_protocol::{self as protocol, CompletionItem, CompletionItemKind};
use swlsp_parser_twig::query as twigquery;
use swlsp_php::PhpIndex;
use swlsp_php_types::Kind;
use swlsp_textutil::lowercase;
use swlsp_twig::{
    IncludeCompletion, IncludePosition, PhpAccessResolver, TemplateVariableCatalog, TwigIndexer,
    TypesTagDeclaration, include_completion_at,
};
use swlsp_uriutil::filepath;

use super::{TwigCompletionProvider, is_twig_identifier, markdown, request_offset};
use crate::completion::common::{protocol_range, text_edit};

pub struct TwigIncludeParameterCompletionProvider {
    twig_index: Option<Arc<TwigIndexer>>,
    php_index: Option<PhpIndex>,
}

#[derive(Default)]
struct Candidate {
    file: String,
    php_type: String,
    php_file: String,
    declaration: Option<TypesTagDeclaration>,
}

impl Candidate {
    fn item(self, name: String, template: &str, edit: Option<protocol::Range>) -> CompletionItem {
        let (rank, detail, documentation) = if let Some(declaration) = self.declaration {
            let (rank, status) = if declaration.optional {
                (1, "Optional")
            } else {
                (0, "Required")
            };
            let mut documentation = format!("{status} input declared in `{template}`.");
            if !declaration.documentation.is_empty() {
                documentation.push_str("\n\n");
                documentation.push_str(&declaration.documentation);
            }
            (
                rank,
                format!("{status} · {}", declaration.ty),
                documentation,
            )
        } else {
            let detail = if self.php_type.is_empty() {
                "Twig template input".to_owned()
            } else {
                self.php_type
            };
            let documentation = if !self.file.is_empty() {
                format!("`{name}` is read in `{}`.", filepath::base(&self.file))
            } else {
                format!(
                    "PHP context value provided to `{template}` by `{}`.",
                    filepath::base(&self.php_file)
                )
            };
            (2, detail, documentation)
        };
        CompletionItem {
            sort_text: sort_key(rank, &name),
            text_edit: edit.map(|range| text_edit(range, &name)),
            label: name,
            kind: Some(CompletionItemKind::VARIABLE),
            detail,
            documentation: markdown(documentation),
            ..Default::default()
        }
    }
}

fn sort_key(rank: u8, name: &str) -> String {
    format!("{rank}_{}_{name}", lowercase(name))
}

fn target(
    twig: &TwigIndexer,
    request: &CompletionRequest,
    context: &IncludeCompletion,
) -> Option<TemplateVariableCatalog> {
    let current = swlsp_uriutil::path(&request.params.text_document.uri).ok()?;
    twig.include_catalog(&context.literal, Some((&current, request.root.as_ref()?)))
        .ok()?
}

impl TwigIncludeParameterCompletionProvider {
    pub fn new(twig_index: Option<Arc<TwigIndexer>>, php_index: Option<PhpIndex>) -> Self {
        Self {
            twig_index,
            php_index,
        }
    }

    fn keys(
        &self,
        ctx: &Context,
        request: &CompletionRequest,
        twig: &TwigIndexer,
        context: IncludeCompletion,
    ) -> Option<Vec<CompletionItem>> {
        let IncludePosition::Key { current } = &context.position else {
            return None;
        };
        let lines = request.line_index()?;
        let edit = current
            .as_ref()
            .map(|(_, range)| protocol_range(*range, lines));
        let supplied = context.supplied_keys();
        let mut template = twigquery::string_value(&context.literal)?;
        let mut php_names = vec![template.clone()];
        let mut candidates = HashMap::<String, Candidate>::new();
        let variables = if let Some(catalog) = target(twig, request, &context) {
            let variables = if catalog.dependencies.iter().any(|d| d.propagate) {
                twig.include_variables(&catalog)
                    .unwrap_or(catalog.variables)
            } else {
                catalog.variables
            };
            template = catalog.template;
            let aliases = twig.template_names(&catalog.file_path);
            if !aliases.is_empty() {
                php_names = aliases;
            }
            for declaration in catalog.parameters {
                let candidate = candidates.entry(declaration.name.clone()).or_default();
                candidate.declaration = Some(declaration);
            }
            variables
        } else {
            twig.get_template_variables(&[&template])
                .unwrap_or_default()
        };
        for variable in variables {
            candidates.entry(variable.name).or_default().file = variable.file_path;
        }
        if let Some(php) = &self.php_index {
            for variable in php.twig_template_variables(&php_names).unwrap_or_default() {
                let candidate = candidates.entry(variable.name).or_default();
                candidate.php_type = variable.ty;
                candidate.php_file = variable.file;
            }
        }
        let mut items = Vec::with_capacity(candidates.len());
        for (name, candidate) in candidates {
            if ctx.is_cancelled() {
                return None;
            }
            if !supplied.contains(&name) {
                items.push(candidate.item(name, &template, edit));
            }
        }
        items.sort_unstable_by(|a, b| a.sort_text.cmp(&b.sort_text));
        Some(items)
    }
}

impl CompletionProvider for TwigIncludeParameterCompletionProvider {
    fn get_completions(&self, ctx: &Context, request: &CompletionRequest) -> Vec<CompletionItem> {
        let Some(twig) = &self.twig_index else {
            return Vec::new();
        };
        if ctx.is_cancelled() || super::lower_ext(&request.params.text_document.uri) != ".twig" {
            return Vec::new();
        }
        request
            .root
            .as_ref()
            .and_then(|root| include_completion_at(root, request_offset(request)?))
            .and_then(|context| self.keys(ctx, request, twig, context))
            .unwrap_or_default()
    }

    fn trigger_characters(&self) -> Vec<String> {
        vec!["{".into(), ",".into(), "'".into(), "\"".into(), ":".into()]
    }
}

impl TwigCompletionProvider {
    /// The key provider owns key slots. For a plain value in a declared slot
    /// replace the broad `{{ ... }}` list with compatible, visible bindings.
    /// All other expressions keep normal Twig completion.
    pub(super) fn include_expression_completions(
        &self,
        ctx: &Context,
        request: &CompletionRequest,
    ) -> Option<Vec<CompletionItem>> {
        let twig = self.twig_indexer.as_deref()?;
        let root = request.root.as_ref()?;
        let context = include_completion_at(root, request_offset(request)?)?;
        let IncludePosition::Value { name, range } = &context.position else {
            return Some(vec![]);
        };
        let catalog = target(twig, request, &context)?;
        let parameter = catalog.parameters.iter().find(|d| d.name == *name)?;
        let expected = parameter.parsed_type()?;
        if matches!(
            expected.kind(),
            Kind::Unknown | Kind::Error | Kind::Never | Kind::Mixed
        ) {
            return None;
        }
        let path = swlsp_uriutil::path(&request.params.text_document.uri).ok()?;
        let resolver =
            PhpAccessResolver::new(self.php_index.as_ref(), Some(twig)).for_document(root);
        let edit = protocol_range(*range, request.line_index()?);
        let mut items = Vec::new();
        for candidate in resolver.visible_variable_names(&path, root, &context.hash) {
            if ctx.is_cancelled() {
                return Some(Vec::new());
            }
            if !is_twig_identifier(&candidate) {
                continue;
            }
            let Some(actual) = resolver.compatible_include_value(
                &path,
                root,
                &context.hash,
                &candidate,
                &expected,
            ) else {
                continue;
            };
            let rank = if candidate == *name {
                0
            } else if actual == expected {
                1
            } else {
                2
            };
            items.push(CompletionItem {
                sort_text: sort_key(rank, &candidate),
                text_edit: Some(text_edit(edit, &candidate)),
                label: candidate,
                kind: Some(CompletionItemKind::VARIABLE),
                detail: actual.to_string(),
                documentation: markdown(format!(
                    "Argument `{name}` in `{}` expects `{expected}`.",
                    catalog.template
                )),
                ..Default::default()
            });
        }
        items.sort_unstable_by(|a, b| a.sort_text.cmp(&b.sort_text));
        Some(items)
    }
}
