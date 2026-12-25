//! Infer declarations only for external names the template actually reads.
//! A missing input and an input explicitly set to null are different facts.

use std::collections::{BTreeMap, HashSet};

use swlsp_parser_twig::syntax::*;
use swlsp_php::TwigTemplateContext;
use swlsp_php_types::{Kind, Type, contains_uncertain};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use crate::context::{MAX_SITES, Provided, node_at};
use crate::macros::{direct_child, literal_name};
use crate::php_access::parse_twig_annotation_type;
use crate::template_variable::template_inputs_where;
use crate::undefined::{is_bound_around, is_variable_read};
use crate::{IncludeCall, PhpAccessResolver};

#[derive(Debug, PartialEq, Eq)]
pub struct InferredInput {
    pub name: String,
    pub ty: Type,
    pub optional: bool,
}

#[derive(Default)]
struct Evidence {
    values: Vec<Type>,
    optional: bool,
}

impl Evidence {
    fn php(&mut self, ty: Option<&str>) {
        if let Some(ty) = ty {
            self.values
                .push(swlsp_php_types::parse(ty).unwrap_or_else(|_| Type::unknown()));
        } else {
            self.optional = true;
        }
    }

    fn finish(self, name: String) -> Option<InferredInput> {
        let types = self
            .values
            .iter()
            .map(input_type)
            .collect::<Option<Vec<_>>>()?;
        if types.is_empty() {
            return None;
        }
        let ty = Type::union(types);
        let text = ty.to_string();
        if ty.kind() == Kind::Null
            || text.contains(['\'', '\r', '\n'])
            || text.contains("%}")
            || parse_twig_annotation_type(&text)? != ty
        {
            return None;
        }
        Some(InferredInput {
            name,
            ty,
            optional: self.optional,
        })
    }
}

// Widen PHP literal types so future callers can supply different values.
fn input_type(ty: &Type) -> Option<Type> {
    match ty.kind() {
        Kind::LiteralString => Some(Type::string()),
        Kind::LiteralInt => Some(Type::int()),
        Kind::LiteralFloat => Some(Type::float()),
        Kind::True | Kind::False => Some(Type::bool()),
        Kind::List | Kind::NonEmptyList => Some(Type::list(input_type(&ty.argument(0))?)),
        Kind::Array | Kind::NonEmptyArray => Some(Type::array(
            input_type(&ty.argument(0))?,
            input_type(&ty.argument(1))?,
        )),
        Kind::ArrayShape | Kind::ObjectShape => {
            let mut fields = ty.fields().to_vec();
            for field in &mut fields {
                field.ty = input_type(&field.ty)?;
            }
            Some(if ty.kind() == Kind::ArrayShape {
                Type::array_shape(fields, ty.is_open_shape())
            } else {
                Type::object_shape(fields, ty.is_open_shape())
            })
        }
        Kind::Union => Some(Type::union(
            ty.arguments()
                .iter()
                .map(input_type)
                .collect::<Option<Vec<_>>>()?,
        )),
        Kind::Error | Kind::Never | Kind::Void | Kind::Parent | Kind::SelfType | Kind::Static => {
            None
        }
        _ if contains_uncertain(ty) => None,
        _ => Some(ty.clone()),
    }
}

impl PhpAccessResolver<'_> {
    pub fn infer_template_inputs(
        &self,
        path: &str,
        root: &SyntaxNode,
        renders: &[TwigTemplateContext],
        cancelled: impl Fn() -> bool,
    ) -> Vec<InferredInput> {
        let Some(twig) = self.twig else { return vec![] };
        if renders.iter().any(|context| context.open) {
            return vec![];
        }
        let sites = self.caller_sites(twig, path);
        if sites.len() > MAX_SITES || (sites.is_empty() && renders.is_empty()) {
            return vec![];
        }
        let mut inputs = self.input_reads(path, root, renders, &cancelled);
        if inputs.is_empty() {
            return vec![];
        }
        for site in sites.iter() {
            if cancelled() {
                return vec![];
            }
            if site.template.contains('*') || crate::path::same_path(&site.file_path, path) {
                continue;
            }
            let Some(caller) = self.caller_root(twig, &site.file_path) else {
                return vec![];
            };
            let Some(tag) = Self::caller_tag(&caller, site) else {
                return vec![];
            };
            let resolver = self.in_template(&site.file_path, &caller);
            if !resolver.observe_caller(&site.file_path, &caller, &tag, &mut inputs, &cancelled) {
                return vec![];
            }
        }
        if cancelled() {
            return vec![];
        }
        let mut result: Vec<_> = inputs
            .into_iter()
            .filter_map(|(name, facts)| facts.finish(name))
            .collect();
        result.sort_by_key(|input| input.optional);
        result
    }

    fn input_reads(
        &self,
        path: &str,
        root: &SyntaxNode,
        renders: &[TwigTemplateContext],
        cancelled: &impl Fn() -> bool,
    ) -> BTreeMap<String, Evidence> {
        let declared = self.declarations_for(root);
        let mut inputs = BTreeMap::new();
        let is_candidate_read = |node: &SyntaxNode| {
            is_variable_read(node)
                && !node.ancestors().any(|a| {
                    a.kind() == TWIG_MACRO
                        || (matches!(a.kind(), TWIG_WITH | TWIG_EMBED)
                            && crate::inference::scoped_hash_binding(
                                &a,
                                node,
                                &literal_name(node).0,
                            )
                            .is_some())
                })
                && !is_bound_around(node, &literal_name(node).0)
        };
        let reads = template_inputs_where(path, root, &[], is_candidate_read);
        let unguarded: HashSet<String> = template_inputs_where(path, root, &[], |node| {
            is_candidate_read(node)
                && !crate::narrowing::tolerates_null(node)
                && !self.guarded_defined(root, node)
        })
        .into_iter()
        .map(|read| read.name)
        .collect();
        for read in reads {
            if cancelled() {
                return BTreeMap::new();
            }
            let name = read.name;
            if declared.contains_key(&name)
                || self.is_global(&name)
                || !name.is_ascii()
                || !crate::dump_type::is_identifier(&name)
            {
                continue;
            }
            let Some(node) = node_at(root, read.range, &[TWIG_LITERAL_NAME]) else {
                continue;
            };
            if node.ancestors().any(|a| a.kind() == TWIG_PROP_DECLARATION) {
                continue;
            }
            let mut facts = Evidence {
                optional: !unguarded.contains(&name),
                ..Default::default()
            };
            for context in renders {
                if context.renders.is_empty() {
                    facts.php(
                        context
                            .variables
                            .iter()
                            .find(|v| v.name == name)
                            .map(|v| v.ty.as_str()),
                    );
                } else {
                    for call in &context.renders {
                        facts.php(call.get(&name).map(String::as_str));
                    }
                }
            }
            inputs.insert(name, facts);
        }
        inputs
    }

    fn observe_caller(
        &self,
        path: &str,
        root: &SyntaxNode,
        tag: &SyntaxNode,
        inputs: &mut BTreeMap<String, Evidence>,
        cancelled: &impl Fn() -> bool,
    ) -> bool {
        let child = matches!(tag.kind(), TWIG_EXTENDS | SHOPWARE_TWIG_SW_EXTENDS);
        let (arguments, isolated) = if child {
            (Vec::new(), false)
        } else if let Some(arguments) = self.render_arguments(root, tag) {
            (arguments, true)
        } else {
            let header =
                direct_child(tag, TWIG_EMBED_STARTING_BLOCK).unwrap_or_else(|| tag.clone());
            // An opaque include/embed (dynamic map, spread, computed key, syntax
            // error) can supply any variable with any type; do not pretend it
            // omitted inputs.
            let Some(call) = IncludeCall::parse(header) else {
                return false;
            };
            (call.arguments, call.isolated)
        };
        let caller_open = self
            .php
            .is_some_and(|php| php.twig_template_context_open(&self.template_names(path)));
        for (name, facts) in inputs {
            if cancelled() {
                return false;
            }
            if let Some(argument) = arguments.iter().find(|a| a.name == *name) {
                facts
                    .values
                    .push(self.include_argument_type(path, root, argument));
                continue;
            }
            let provided = if child {
                Provided::Child
            } else if !isolated {
                Provided::Context
            } else {
                facts.optional = true;
                continue;
            };
            let value = self.provided_type(path, root, tag, name, &provided);
            if value.is_unknown() {
                let bound_unknown = caller_open
                    || if child {
                        self.top_level_binding(root, name).is_some()
                    } else {
                        self.visible_variable_names(path, root, tag).contains(name)
                    };
                if bound_unknown {
                    facts.values.push(Type::unknown());
                } else {
                    facts.optional = true;
                }
            } else {
                facts.optional |= self
                    .declarations_for(root)
                    .get(name)
                    .is_some_and(|d| d.optional);
                facts.values.push(value);
            }
        }
        true
    }
}

/// A single insertion keeps existing annotations, comments and trivia intact.
pub fn types_tag_insertion(
    root: &SyntaxNode,
    source: &str,
    inputs: &[InferredInput],
) -> Option<(u32, String)> {
    if inputs.is_empty() {
        return None;
    }
    let lines = inputs
        .iter()
        .map(|input| {
            let optional = if input.optional { "?" } else { "" };
            let ty = input.ty.to_string().replace('\\', "\\\\");
            format!("{}{optional}: '{ty}'", input.name)
        })
        .collect::<Vec<_>>();
    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut tags = root.children().filter(|n| n.kind() == TWIG_TYPES);
    if let Some(tag) = tags.next() {
        if tags.next().is_some() {
            return None;
        }
        let end = crate::types_tag::closing_brace(&tag)?.text_range().start();
        let offset = tag.child_token_of_kind(TK_OPEN_CURLY)?.text_range().end();
        let body = source.get(usize::from(offset)..usize::from(end))?;
        if !body.trim().is_empty() && crate::types_tag::template_parameters(root).is_empty() {
            return None;
        }
        let padding = body.get(..body.len() - body.trim_start().len())?;
        let prefix = if padding.is_empty() { " " } else { padding };
        let suffix = if body.trim().is_empty() { "" } else { "," };
        return Some((
            offset.into(),
            format!("{prefix}{}{suffix}", lines.join(&format!(",{prefix}"))),
        ));
    }
    let mut offset = source.len() - source.trim_start_matches('\u{feff}').len();
    if let Some(extends) = root
        .children()
        .find(|node| matches!(node.kind(), TWIG_EXTENDS | SHOPWARE_TWIG_SW_EXTENDS))
    {
        let end = usize::from(extends.text_range().end());
        let tail = source.get(end..)?;
        let spaces = tail.len() - tail.trim_start_matches([' ', '\t']).len();
        let rest = &tail[spaces..];
        if let Some(nl) = ["\r\n", "\n"].into_iter().find(|nl| rest.starts_with(nl)) {
            offset = end + spaces + nl.len();
        } else if rest.is_empty() {
            let entries = lines.join(&format!(",{newline}    "));
            return Some((
                (end + spaces) as u32,
                format!("{newline}{{% types {{{newline}    {entries}{newline}}} %}}"),
            ));
        } else {
            offset = end + spaces;
        }
    }
    let entries = lines.join(&format!(",{newline}    "));
    Some((
        offset as u32,
        format!("{{% types {{{newline}    {entries}{newline}}} %}}{newline}"),
    ))
}
