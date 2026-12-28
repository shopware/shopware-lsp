//! Check only known component inputs. Symfony forwards extra keys as HTML
//! attributes, and embedded components can see the surrounding Twig context.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionScope, InspectionSpec, Problem, TextDocument};
use swlsp_php::PhpIndex;
use swlsp_php_types::Type;
use swlsp_syntax::{SyntaxNode, TextRange};
use swlsp_twig::{PhpAccessResolver, TwigIndexer};
use swlsp_twigcomponent::{Index, PropArgument, PropCall, PropInput, prop_calls};

use super::argument::{ArgumentEdit, incompatible, typo_candidate, unquote_literal};
use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer, inputs};

const MISSING: &str = "twig.component.prop.missing";
const TYPE: &str = "twig.component.prop.type";
const TYPO: &str = "twig.component.prop.typo";
#[cfg(test)]
pub(crate) const PROP_FIX: &str = swlsp_ide::inspections::REVALIDATED_EDIT_FIX_ID;

pub(crate) struct ComponentPropAnalyzer {
    pub components: Arc<Index>,
    pub twig: Arc<TwigIndexer>,
    pub php: Option<PhpIndex>,
}

impl DeclaredAnalyzer for ComponentPropAnalyzer {
    const INSPECTION: InspectionSpec = InspectionSpec {
        id: "twig.component.prop",
        description: "Missing, misspelled or incompatible props passed to Symfony UX Twig components.",
        domain: "symfony.twigComponents",
        scope: InspectionScope::Framework,
        languages: &[LanguageId::Twig],
        source: "twig",
        codes: &[MISSING, TYPO, TYPE],
    };
}

impl ProblemAnalyzer for ComponentPropAnalyzer {
    fn input_revision(&self, _: &TextDocument) -> Option<u64> {
        // The component index also tracks the PHP and Twig indexes it consumes.
        Some(inputs(&self.components))
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        if super::lower_ext(&document.uri) != ".twig"
            || super::member::is_vue_template(&document.uri)
            || !swlsp_twigcomponent::has_component_calls(document.source())
        {
            return Ok(vec![]);
        }
        let Some(root) = document.root() else {
            return Ok(vec![]);
        };
        let path = swlsp_uriutil::path(&document.uri)?;
        let mut problems = Vec::new();
        let resolver = OnceCell::new();
        let mut contracts = HashMap::new();
        for call in prop_calls(&root) {
            ctx.check()?;
            // Repeated calls, including unresolved ones, share one lookup.
            let props = match contracts.entry(call.name.clone()) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert(self.components.prop_inputs(&call.name)?)
                }
            };
            if props.is_empty() {
                continue;
            }
            let check = Check {
                call: &call,
                path: &path,
                root: &root,
                source: document.source(),
                resolver: resolver.get_or_init(|| {
                    PhpAccessResolver::new(self.php.as_ref(), Some(&self.twig)).for_document(&root)
                }),
            };
            check.inspect(ctx, props, &mut problems)?;
        }
        Ok(problems)
    }
}

struct Check<'a> {
    call: &'a PropCall,
    path: &'a str,
    root: &'a SyntaxNode,
    source: &'a str,
    resolver: &'a PhpAccessResolver<'a>,
}

impl Check<'_> {
    fn inspect(
        &self,
        ctx: &Context,
        props: &[PropInput],
        problems: &mut Vec<Problem>,
    ) -> Result<(), BoxError> {
        let mut supplied: HashSet<_> = self
            .call
            .arguments
            .iter()
            .map(|a| a.name.as_str())
            .collect();
        for arg in &self.call.arguments {
            ctx.check()?;
            if let Some(input) = props.iter().find(|p| p.name == arg.name) {
                if let Some(problem) = self.type_problem(arg, input) {
                    problems.push(problem);
                }
            } else if !forwarded_attribute(&arg.name)
                && let Some(input) = typo_candidate(&arg.name, props, &supplied, |p| &p.name)
            {
                let name = &input.name;
                supplied.insert(name);
                problems.push(self.problem(
                    TYPO,
                    arg.range,
                    input,
                    format!(
                        "Unknown prop '{}' for '{}'. Did you mean '{name}'?",
                        arg.name, self.call.name
                    ),
                    Some(ArgumentEdit {
                        title: format!("Rename prop '{}' to '{name}'", arg.name),
                        range: arg.range,
                        replacement: arg.rename(name),
                    }),
                ));
            }
        }
        let visible = OnceCell::new();
        for input in props {
            ctx.check()?;
            let name = &input.name;
            if !input.required || supplied.contains(name.as_str()) {
                continue;
            }
            if input.template
                && (self.resolver.is_global(name)
                    || (self.call.embedded
                        && visible
                            .get_or_init(|| {
                                self.resolver.visible_variable_names(
                                    self.path,
                                    self.root,
                                    &self.call.header,
                                )
                            })
                            .contains(name)))
            {
                continue;
            }
            let edit = self
                .resolver
                .can_forward_input(
                    self.path,
                    self.root,
                    &self.call.header,
                    name,
                    input.ty.as_ref().unwrap_or(&Type::mixed()),
                )
                .then(|| self.call.insertion(self.source, name))
                .flatten()
                .map(|(offset, replacement)| ArgumentEdit {
                    title: format!("Pass '{name}' to '{}'", self.call.name),
                    range: TextRange::empty(offset),
                    replacement,
                });
            problems.push(self.problem(
                MISSING,
                self.call.range,
                input,
                format!("Missing required prop '{name}' for '{}'.", self.call.name),
                edit,
            ));
        }
        Ok(())
    }

    fn type_problem(&self, arg: &PropArgument, input: &PropInput) -> Option<Problem> {
        struct TwigExprResolver<'a>(&'a PhpAccessResolver<'a>);
        impl swlsp_twigcomponent::ExpressionTypeResolver for TwigExprResolver<'_> {
            fn expression_type(
                &self,
                path: &str,
                root: &SyntaxNode,
                expr: Option<&SyntaxNode>,
            ) -> Type {
                self.0.expression_type(path, root, expr)
            }

            fn name_type_at(
                &self,
                path: &str,
                root: &SyntaxNode,
                anchor: &SyntaxNode,
                name: &str,
            ) -> Type {
                self.0.name_type_at(path, root, anchor, name)
            }
        }
        let expected = input.ty.as_ref()?;
        let resolver = TwigExprResolver(self.resolver);
        let actual = arg.ty(&resolver, self.path, self.root, &self.call.header);
        if !incompatible(self.resolver.snapshot(), &actual, expected) {
            return None;
        }
        let range = arg.value_range;
        let text = self
            .source
            .get(usize::from(range.start())..usize::from(range.end()))?;
        let edit = unquote_literal(text, expected).map(|literal| {
            let (range, replacement) = if self.call.html() {
                (TextRange::empty(arg.range.start()), ":".to_owned())
            } else {
                (range, literal.to_owned())
            };
            ArgumentEdit {
                title: format!("Pass {literal} as {expected}"),
                range,
                replacement,
            }
        });
        Some(self.problem(
            TYPE,
            range,
            input,
            format!(
                "Prop '{}' for '{}' expects {expected}, got {actual}.",
                input.name, self.call.name
            ),
            edit,
        ))
    }

    fn problem(
        &self,
        id: &str,
        range: TextRange,
        input: &PropInput,
        message: String,
        edit: Option<ArgumentEdit>,
    ) -> Problem {
        Problem {
            id: id.into(),
            range,
            message,
            source: "twig".into(),
            payload: Some(serde_json::json!({
                "component": self.call.name, "target": input.file,
                "prop": input.name, "expected": input.ty.as_ref().map(Type::to_string),
            })),
            fixes: edit
                .into_iter()
                .map(|edit| edit.into_fix(self.source))
                .collect(),
            ..Problem::default()
        }
    }
}

fn forwarded_attribute(name: &str) -> bool {
    name.contains(['-', ':', '.'])
        || matches!(
            name,
            "attributes"
                | "key"
                | "id"
                | "class"
                | "style"
                | "title"
                | "role"
                | "tabindex"
                | "lang"
                | "dir"
                | "hidden"
                | "name"
                | "type"
                | "value"
                | "href"
                | "target"
                | "rel"
                | "src"
                | "alt"
                | "width"
                | "height"
                | "disabled"
                | "readonly"
                | "required"
                | "placeholder"
                | "checked"
                | "selected"
                | "for"
                | "autofocus"
                | "autocomplete"
                | "form"
                | "slot"
        )
}
