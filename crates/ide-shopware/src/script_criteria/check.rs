//! Validate only references whose criteria and entity are unambiguous.
use crate::dal_criteria::check::{UnknownField, check_path, closest};
use swlsp_lsp::{BoxError, Context, TextDocument};
use swlsp_shopware_dal::{Definition, unique_entity_definition};
use swlsp_twig::{
    LiteralCompletion, PhpAccessResolver, literal_hash_entries, nested_literal_hashes,
};

use super::{Role, ScriptCriteria, association_scope, field_paths, scoped_definition, shape};

#[derive(Default)]
pub(crate) struct CriteriaIssues {
    pub fields: Vec<UnknownField>,
    pub structure: Vec<super::StructureIssue>,
}

impl ScriptCriteria {
    pub(crate) fn input_revision(&self) -> Option<u64> {
        Some(
            self.catalog
                .input_revision()?
                .wrapping_add(self.twig.revision())
                .wrapping_add(crate::diagnostics::inputs(&self.php)),
        )
    }

    pub(crate) fn check(
        &self,
        ctx: &Context,
        document: &TextDocument,
        path: &str,
    ) -> Result<CriteriaIssues, BoxError> {
        let Some(root) = document.root() else {
            return Ok(CriteriaIssues::default());
        };
        let resolver =
            PhpAccessResolver::new(self.php.as_ref(), Some(&self.twig)).for_document(&root);
        let uses = resolver.script_criteria_uses(path, &root, || ctx.is_cancelled());
        ctx.check()?;
        let mut result = CriteriaIssues::default();
        // A result may come from an alias of the criteria. Its name list
        // does not depend on the field catalog or on other uses of the hash.
        for lookup in uses.unknown_aggregations {
            ctx.check()?;
            let range = lookup.range;
            let Some(name) = document
                .source()
                .get(usize::from(range.start())..usize::from(range.end()))
            else {
                continue;
            };
            let suggestion = closest(name, lookup.results.keys().map(String::as_str))
                .filter(|candidate| candidate.trim() == *candidate);
            result
                .structure
                .push(super::StructureIssue::UnknownAggregation {
                    name: name.to_owned(),
                    range,
                    suggestion: suggestion.map(str::to_owned),
                });
        }
        if uses.hashes.is_empty() {
            return Ok(result);
        }
        let Some(snapshot) = self.catalog.snapshot(ctx) else {
            ctx.check()?;
            return Ok(result);
        };
        for usage in uses.hashes {
            let hash = usage.expression;
            let entity = usage.entity;
            let sales_channel = usage.sales_channel;
            for entry in literal_hash_entries(&hash) {
                ctx.check()?;
                check_entry(
                    &snapshot.definitions,
                    &entity,
                    sales_channel,
                    document.source(),
                    &entry,
                    &mut result.fields,
                );
            }
            for (path, object) in nested_literal_hashes(&hash) {
                ctx.check()?;
                let (associations, steps) = association_scope(&path);
                let Some(kind) = shape::object(steps, &object) else {
                    continue;
                };
                if scoped_definition(&snapshot.definitions, &entity, &associations).is_none()
                    || document
                        .parse_errors()
                        .iter()
                        .any(|error| object.text_range().contains(error.range.start()))
                {
                    continue;
                }
                super::structure::check(kind, &object, &mut result.structure);
            }
        }
        Ok(result)
    }
}

fn check_entry(
    definitions: &[Definition],
    entity: &str,
    sales_channel: bool,
    source: &str,
    entry: &LiteralCompletion,
    result: &mut Vec<UnknownField>,
) {
    let (associations, steps) = association_scope(&entry.path);
    // Only field values in an aggregation can refer to DAL properties.
    // Avoid resolving its parent buckets for every key, range and label.
    if let [swlsp_twig::LiteralStep::Key(root), ..] = steps
        && root == "aggregations"
        && (entry.key_hash.is_some()
            || !matches!(steps.last(), Some(swlsp_twig::LiteralStep::Key(name)) if name == "field"))
    {
        return;
    }
    let Some(role) = shape::classify(steps, entry) else {
        return;
    };
    if matches!(
        role,
        Role::Names(..) | Role::Typed(_) | Role::Entity | Role::EntityDefinition
    ) {
        return;
    }
    let Some(mut definition) = scoped_definition(definitions, entity, &associations) else {
        return;
    };
    if let Role::Selection(name) = &role {
        let Some(selected) = unique_entity_definition(definitions, name) else {
            return;
        };
        definition = selected;
    }
    let qualified = matches!(role, Role::Fields | Role::SimpleSort | Role::BucketSort);
    for path in field_paths(source, entry.range, matches!(role, Role::SimpleSort)) {
        if matches!(role, Role::BucketSort) && path.value == "_count" {
            continue;
        }
        let Some(mut field) = check_path(
            definitions,
            definition,
            path,
            qualified,
            matches!(role, Role::Associations),
        ) else {
            continue;
        };
        if sales_channel && field.is_sales_channel_field(definitions) {
            continue;
        }
        // Never rewrite a Twig hash key into a duplicate.
        if entry.key_hash.is_some()
            && let Some(candidate) = &field.suggestion
        {
            let mut key = path.value.to_owned();
            let from = usize::from(field.range.start() - path.start);
            key.replace_range(from..from + field.name.len(), candidate);
            if entry.supplied_keys().contains(&key) {
                field.suggestion = None;
            }
        }
        result.push(field);
    }
}
