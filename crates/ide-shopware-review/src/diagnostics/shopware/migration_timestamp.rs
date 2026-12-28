//! Detect deliberately spaced timestamps without treating a single round
//! number as evidence. Never offer to renumber deployed migrations.
use std::collections::HashMap;
use std::sync::Arc;

use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionSpec, Problem, RuleSpec, TextDocument};
use swlsp_php::PhpIndex;
use swlsp_php_semantic::Symbol;
use swlsp_php_types::Kind;
use swlsp_uriutil::filepath;

use super::php_migration_step::MIGRATION_STEP_CLASS;
use super::util::equal_php_name;
use crate::diagnostics::{ProjectAnalysis, SummaryHandle, inputs};

const RULE: RuleSpec = RuleSpec::hint(
    "shopware.migration_step.timestamp_sequence",
    "Generate new steps with bin/console database:create-migration. Keep the timestamps of released migrations unchanged.",
)
.exceptions("Requires a regular sequence of at least three literal timestamps in the same directory. An isolated round number is accepted.")
.opt_out("Suppress the hint for deliberately sequenced or already shipped migrations.");
const METHOD: &str = "getCreationTimestamp";

pub(crate) struct MigrationTimestamps(pub Option<PhpIndex>);

/// Index by directory to avoid combining unrelated extensions. Remember
/// paths so an unsaved timestamp replaces the old one in the comparison.
#[derive(Default)]
pub(crate) struct Directory {
    by_time: HashMap<i64, Vec<String>>,
}

impl Directory {
    fn sequence(&self, value: i64, path: &str) -> bool {
        let has = |t| {
            self.by_time
                .get(&t)
                .is_some_and(|paths| paths.iter().any(|p| p != path))
        };
        // Consecutive seconds count only near a round million. Larger
        // increments must also align to their step, e.g. …100, …200, …300.
        [1, 100, 100_000].into_iter().any(|step| {
            if value % step != 0 || (step == 1 && value % 1_000_000 >= 100) {
                return false;
            }
            let before = has(value - step);
            let after = has(value + step);
            (before && after)
                || (before && has(value - 2 * step))
                || (after && has(value + 2 * step))
        })
    }
}

fn timestamp(method: &Symbol) -> Option<i64> {
    let [ret] = method.literal_returns() else {
        return None;
    };
    if ret.ty.kind() != Kind::LiteralInt {
        return None;
    }
    let value = swlsp_textutil::parse_int_literal(&ret.value.replace('_', ""))?;
    (1_000_000_000..=9_999_999_999)
        .contains(&value)
        .then_some(value)
}

impl ProjectAnalysis for MigrationTimestamps {
    type Summary = HashMap<String, Directory>;
    const INSPECTION: InspectionSpec = InspectionSpec::new(
        "shopware.migration_step.timestamps",
        "Suggests using the migration generator when several nearby migrations have evenly spaced, round timestamps.",
        "shopware",
        &[LanguageId::Php],
        "shopware-lsp",
    );
    const RULES: &'static [RuleSpec] = &[RULE];
    fn revision(&self) -> u64 {
        inputs(&self.0)
    }
    fn summarize(&self, ctx: &Context) -> Result<Self::Summary, BoxError> {
        let mut result = Self::Summary::new();
        let Some(index) = &self.0 else {
            return Ok(result);
        };
        let snapshot = index.semantic_snapshot();
        for class in snapshot.direct_subtypes(MIGRATION_STEP_CLASS) {
            ctx.check()?;
            for method in snapshot.members(class.id.as_str(), METHOD) {
                if let Some(value) = timestamp(&method) {
                    result
                        .entry(filepath::dir(&class.path))
                        .or_default()
                        .by_time
                        .entry(value)
                        .or_default()
                        .push(class.path.to_string());
                }
            }
        }
        Ok(result)
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
        summary: &SummaryHandle<'_, Self>,
    ) -> Result<Vec<Problem>, BoxError> {
        if document.language != Some(LanguageId::Php) || !document.source().contains(METHOD) {
            return Ok(Vec::new());
        }
        let Some(index) = &self.0 else {
            return Ok(Vec::new());
        };
        let Some(state) = swlsp_lsp_phpanalysis::for_document(index, document)? else {
            return Ok(Vec::new());
        };
        let live = &state.document;
        let mut result = Vec::new();
        for method in &live.symbols {
            if method.name.as_str() != METHOD {
                continue;
            }
            ctx.check()?;
            let Some(value) = timestamp(method) else {
                continue;
            };
            if value % 100 != 0 && value % 1_000_000 >= 100 {
                continue;
            }
            if !live.symbols.iter().any(|class| {
                class.id == method.container
                    && class
                        .extends()
                        .iter()
                        .any(|n| equal_php_name(n, MIGRATION_STEP_CLASS))
            }) {
                continue;
            }
            if let Some(directory) = summary.get()?.get(&filepath::dir(&live.path))
                && directory.sequence(value, &live.path)
                && let [ret] = method.literal_returns()
            {
                result.push(Problem::from_rule(
                    &RULE,
                    ret.range,
                    "This timestamp belongs to a regular sequence. Use bin/console database:create-migration for new steps and keep shipped timestamps unchanged",
                ));
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::Directory;

    #[test]
    fn only_round_sequences_with_distinct_neighbors_count() {
        for (start, step, expected) in [
            (1_750_000_000, 1, true),
            (1_750_123_456, 1, false),
            (1_700_000_100, 100, true),
            (1_700_000_129, 100, false),
            (1_700_000_000, 100_000, true),
        ] {
            let mut directory = Directory::default();
            directory.by_time.insert(start, vec!["a.php".into()]);
            directory
                .by_time
                .insert(start + step * 2, vec!["b.php".into()]);
            assert_eq!(directory.sequence(start + step, "c.php"), expected);
            assert!(!directory.sequence(start + step, "a.php"));
        }
    }
}
