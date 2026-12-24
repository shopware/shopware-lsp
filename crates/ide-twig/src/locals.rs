//! Local Twig bindings share scope resolution across all three requests.
use swlsp_ide::occurrences::{Occurrence, OccurrenceProvider, OccurrenceResolver};
use swlsp_language::LanguageId;
use swlsp_lsp::{Context, SyntaxContext};
use swlsp_syntax::SyntaxNodeExt as _;

pub(crate) struct TwigLocals;
pub(crate) const LOCALS: OccurrenceProvider<TwigLocals> = OccurrenceProvider(TwigLocals);

pub(crate) fn valid_rename_target(name: &str) -> bool {
    crate::completion::is_twig_identifier(name)
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "true" | "false" | "null" | "none" | "loop" | "in" | "is" | "not" | "and" | "or"
        )
}

impl OccurrenceResolver for TwigLocals {
    const LANGUAGE: LanguageId = LanguageId::Twig;

    fn occurrences(
        &self,
        ctx: &Context,
        syntax: &SyntaxContext,
        _offset: u32,
        rename_to: Option<&str>,
    ) -> Option<impl Iterator<Item = Occurrence>> {
        if rename_to.is_some_and(|name| !valid_rename_target(name)) {
            return None;
        }
        let name = swlsp_twig::reference_name_at(syntax.node.as_ref()?)?;
        let locals =
            swlsp_twig::local_occurrences(syntax.root.as_ref()?, &name, rename_to, || {
                ctx.is_cancelled()
            })?;
        Some(locals.into_iter().map(move |local| Occurrence {
            range: local.range,
            declaration: local.declaration,
            // Preserve the exported key of a shorthand hash entry.
            replacement: if local.shorthand {
                rename_to.map(|next| format!("{}: {next}", name.text_string().trim()))
            } else {
                None
            },
        }))
    }
}
