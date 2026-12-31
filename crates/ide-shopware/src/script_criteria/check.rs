//! Validate only references whose criteria and entity are unambiguous.
use crate::dal_criteria::check::{DeprecatedField, PathCheck, UnknownField, closest, walk_path};
use crate::dal_criteria::choices::{Checks, ChoiceIssue};
use swlsp_lsp::{BoxError, Context, TextDocument};
use swlsp_shopware_dal::{Definition, association_target, unique_entity_definition};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};
use swlsp_twig::{
    LiteralCompletion, PhpAccessResolver, literal_hash_entries, nested_literal_hashes,
};

use super::{Role, ScriptCriteria, association_scope, field_paths, scoped_definition, shape};

#[derive(Default)]
pub(crate) struct CriteriaIssues {
    pub fields: Vec<UnknownField>,
    pub deprecated: Vec<DeprecatedField>,
    pub structure: Vec<super::StructureIssue>,
    pub choices: Vec<ChoiceIssue>,
}

impl ScriptCriteria {
    pub(crate) fn input_revision(&self) -> Option<u64> {
        Some(
            self.catalog
                .input_revision()?
                .wrapping_add(self.catalog.options.input_revision())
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
        let mut checks = Checks::new(&self.catalog.options);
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
                    &mut result,
                );
            }
            for (path, object) in nested_literal_hashes(&hash) {
                ctx.check()?;
                let (associations, steps) = association_scope(&path);
                let Some(kind) = shape::object(steps, &object) else {
                    continue;
                };
                let Some(owner) = scoped_definition(&snapshot.definitions, &entity, &associations)
                else {
                    continue;
                };
                if document
                    .parse_errors()
                    .iter()
                    .any(|error| object.text_range().contains(error.range.start()))
                {
                    continue;
                }
                let Some(properties) = swlsp_twig::literal_properties(&object) else {
                    continue;
                };
                super::structure::check(
                    &kind,
                    &properties,
                    object.range_trimmed_trivia(),
                    &mut result.structure,
                );
                let mut filter = super::filter::Filters {
                    ctx,
                    source: document.source(),
                    definitions: &snapshot.definitions,
                    checks: &mut checks,
                    issues: &mut result.choices,
                };
                filter.check(owner, kind, &properties);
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
    result: &mut CriteriaIssues,
) {
    let Some((definition, role)) = resolve_entry(definitions, entity, entry) else {
        return;
    };
    if matches!(role, Role::EntityDefinition) {
        return;
    }
    let qualified = matches!(role, Role::Fields | Role::SimpleSort | Role::BucketSort);
    // The script reads a selected field from the result by its name.
    let selected = matches!(role, Role::Selection(_))
        || matches!(
            association_scope(&entry.path).1,
            [swlsp_twig::LiteralStep::Key(key), ..] if key == "fields"
        );
    // Never rewrite a Twig hash key into a duplicate.
    let duplicates = |path: &swlsp_shopware_dal::FieldPath<'_>, range: TextRange, name: &str| {
        let mut key = path.value.to_owned();
        let from = usize::from(range.start() - path.start);
        key.replace_range(from..from + usize::from(range.len()), name);
        entry.key_hash.is_some() && entry.supplied_keys().contains(&key)
    };
    for path in field_paths(source, entry.range, matches!(role, Role::SimpleSort)) {
        if matches!(role, Role::BucketSort) && path.value == "_count" {
            continue;
        }
        let first = result.deprecated.len();
        let check = walk_path(
            definitions,
            definition,
            path,
            qualified,
            matches!(role, Role::Associations),
            &mut result.deprecated,
        );
        for field in &mut result.deprecated[first..] {
            field.replacement = field
                .replacement
                .take()
                .filter(|name| !selected && !duplicates(&path, field.range, name));
        }
        let Some(PathCheck::Unknown(mut field)) = check else {
            continue;
        };
        if sales_channel && field.is_sales_channel_field(definitions) {
            continue;
        }
        field.suggestion = field
            .suggestion
            .filter(|name| !duplicates(&path, field.range, name));
        result.fields.push(field);
    }
}

fn resolve_entry<'d>(
    definitions: &'d [Definition],
    entity: &str,
    entry: &LiteralCompletion,
) -> Option<(&'d Definition, Role)> {
    let (associations, steps) = association_scope(&entry.path);
    // Only field values and entity definitions in an aggregation can refer to DAL properties.
    // Avoid resolving its parent buckets for every key, range and label.
    if let [swlsp_twig::LiteralStep::Key(root), ..] = steps
        && root == "aggregations"
        && (entry.key_hash.is_some()
            || !matches!(steps.last(), Some(swlsp_twig::LiteralStep::Key(name)) if matches!(name.as_str(), "field" | "definition")))
    {
        return None;
    }
    let role = shape::classify(steps, entry)?;
    if matches!(role, Role::Names(..) | Role::Typed(_) | Role::Entity) {
        return None;
    }
    let mut definition = scoped_definition(definitions, entity, &associations)?;
    if let Role::Selection(name) = &role {
        definition = unique_entity_definition(definitions, name)?;
    }
    Some((definition, role))
}

/// AclCriteriaValidator follows associations, fields referenced by filters,
/// sorting, grouping and aggregations, and the targets of entity aggregations.
/// Projection lists (fields, includes and excludes) do not trigger reads.
pub(crate) fn repository_reads<'d>(
    ctx: &Context,
    definitions: &'d [Definition],
    entity: &str,
    source: &str,
    criteria: &SyntaxNode,
    mut visit: impl FnMut(&'d str, TextRange),
) -> Result<(), BoxError> {
    use swlsp_twig::LiteralStep::Key;
    for entry in literal_hash_entries(criteria) {
        ctx.check()?;
        let Some((definition, role)) = resolve_entry(definitions, entity, &entry) else {
            continue;
        };
        if matches!(role, Role::Selection(_))
            || matches!(role, Role::Fields)
                && matches!(association_scope(&entry.path).1, [Key(key), ..] if key == "fields")
        {
            continue;
        }
        let qualified = matches!(role, Role::Fields | Role::SimpleSort | Role::BucketSort);
        for path in field_paths(source, entry.range, matches!(role, Role::SimpleSort)) {
            if matches!(role, Role::EntityDefinition) {
                if let Some(target) = unique_entity_definition(definitions, path.value) {
                    visit(&target.name, entry.range);
                }
                continue;
            }
            for step in path.walk(definitions, definition, qualified) {
                if let Some(target) = step
                    .field
                    .and_then(|field| association_target(definitions, field))
                {
                    visit(&target.name, step.segment.range);
                }
            }
        }
    }
    Ok(())
}
