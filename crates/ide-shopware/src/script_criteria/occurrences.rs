use std::sync::Arc;
use swlsp_ide::occurrences::{Occurrence, OccurrenceResolver};
use swlsp_language::LanguageId;
use swlsp_lsp::{Context, SyntaxContext};
use swlsp_twig::ScriptAggregationOccurrences;

use super::{ScriptCriteria, valid_aggregation_name};

pub(crate) struct AggregationNames(pub Arc<ScriptCriteria>);

fn valid_target(name: &str) -> bool {
    // AggregationParser and EntityDefinitionQueryHelper::isValidIdentifier.
    valid_aggregation_name(name)
        && name.trim() == name
        && !name.contains(['`', '?', ':', ';'])
        && !["--", "/*", "*/"]
            .iter()
            .any(|marker| name.contains(marker))
}

impl OccurrenceResolver for AggregationNames {
    const LANGUAGE: LanguageId = LanguageId::Twig;

    fn occurrences(
        &self,
        ctx: &Context,
        syntax: &SyntaxContext,
        offset: u32,
        rename_to: Option<&str>,
    ) -> Option<impl Iterator<Item = Occurrence>> {
        if rename_to.is_some_and(|name| !valid_target(name)) {
            return None;
        }
        let path = swlsp_uriutil::path(&syntax.document.as_ref()?.uri).ok()?;
        let found = ScriptAggregationOccurrences::at(
            self.0.php.as_ref()?,
            &self.0.twig,
            &path,
            syntax.root.as_ref()?,
            offset,
            rename_to,
            || ctx.is_cancelled(),
        )?;
        Some(
            std::iter::once(Occurrence::declaration(found.declaration))
                .chain(found.lookups.into_iter().map(Occurrence::read)),
        )
    }
}
