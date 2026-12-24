//! Shared resolution of Twig app script repository criteria.
mod check;
mod occurrences;
mod shape;
mod structure;

pub(crate) use occurrences::AggregationNames;
pub(crate) use shape::{Choice, ObjectHint};
pub(crate) use structure::StructureIssue;

use std::sync::Arc;
use swlsp_lsp::{Context, SyntaxContext};
use swlsp_php::PhpIndex;
use swlsp_shopware_dal::{
    Definition, Field, FieldPath, association_target, unique_entity_definition,
};
use swlsp_syntax::{TextRange, TextSize};
use swlsp_twig::{
    LiteralCompletion, LiteralStep, PhpAccessResolver, ScriptAggregationLookup, TwigIndexer,
    literal_completion_at,
};

use crate::dal_criteria::{Catalog, Snapshot, scoped_definition};
use shape::Role;

pub(crate) fn valid_aggregation_name(name: &str) -> bool {
    // PHP is_numeric accepts decimal and exponential forms, but not NaN or INF.
    !name.is_empty()
        && !(name.bytes().any(|byte| byte.is_ascii_digit())
            && name.trim_ascii().parse::<f64>().is_ok())
}

pub(crate) struct ScriptCriteria {
    twig: Arc<TwigIndexer>,
    php: Option<PhpIndex>,
    catalog: Arc<Catalog>,
}

impl ScriptCriteria {
    pub(crate) fn new(
        catalog: Arc<Catalog>,
        twig: Arc<TwigIndexer>,
        php: Option<PhpIndex>,
    ) -> Self {
        Self { twig, php, catalog }
    }

    pub(crate) fn aggregation_at(
        &self,
        ctx: &Context,
        syntax: &SyntaxContext,
        offset: u32,
    ) -> Option<ScriptAggregationLookup> {
        ScriptAggregationLookup::at(
            self.php.as_ref()?,
            &self.twig,
            &swlsp_uriutil::path(&syntax.document.as_ref()?.uri).ok()?,
            syntax.root.as_ref()?,
            offset,
            || ctx.is_cancelled(),
        )
    }

    pub(crate) fn at<'a>(
        &self,
        ctx: &Context,
        syntax: &'a SyntaxContext,
        offset: u32,
    ) -> Option<Criteria<'a>> {
        let root = syntax.root.as_ref()?;
        let position = literal_completion_at(root, offset)?;
        let (associations, steps) = association_scope(&position.path);
        let role = shape::classify(steps, &position)?;
        let path = swlsp_uriutil::path(&syntax.document.as_ref()?.uri).ok()?;
        let resolver =
            PhpAccessResolver::new(self.php.as_ref(), Some(&self.twig)).for_document(root);
        let entity = resolver
            .script_criteria_entity(&path, root, &position.expression, || ctx.is_cancelled())?;
        if ctx.is_cancelled() {
            return None;
        }
        Some(Criteria {
            snapshot: self.catalog.snapshot(ctx)?,
            source: syntax.source(),
            offset,
            entity,
            associations,
            role,
            position,
        })
    }
}

pub(crate) struct Criteria<'a> {
    snapshot: Arc<Snapshot>,
    source: &'a str,
    offset: u32,
    entity: String,
    associations: Vec<String>,
    role: Role,
    pub(crate) position: LiteralCompletion,
}

pub(crate) struct Site<'a> {
    pub(crate) definition: &'a Definition,
    pub(crate) range: TextRange,
    pub(crate) kind: SiteKind<'a>,
}

pub(crate) enum SiteKind<'a> {
    Typed(ObjectHint),
    Entity(&'a [Definition]),
    Fields {
        associations_only: bool,
        entity_prefix: bool,
        bucket_count: bool,
    },
    Names(&'static [&'static str], &'static str),
}

pub(crate) struct Reference<'a> {
    pub(crate) range: TextRange,
    pub(crate) definition: &'a Definition,
    pub(crate) field: Option<&'a Field>,
    pub(crate) target: Option<&'a Definition>,
}

impl Reference<'_> {
    pub(crate) fn declaration(&self) -> (&str, TextRange, u32) {
        match self.field {
            Some(field) => (self.definition.field_file(field), field.range, field.line),
            None => (
                &self.definition.file,
                self.definition.name_range,
                self.definition.line,
            ),
        }
    }
}

impl Criteria<'_> {
    pub(crate) fn site(&self) -> Option<Site<'_>> {
        let definitions = &self.snapshot.definitions;
        let scoped = || scoped_definition(definitions, &self.entity, &self.associations);
        let mut owner = None;
        let mut range = self.position.range;
        let kind = match &self.role {
            Role::Typed(hint) => SiteKind::Typed(*hint),
            Role::Names(names, detail) => SiteKind::Names(names, detail),
            Role::Entity => {
                let entity = scoped()?;
                owner = Some(entity);
                SiteKind::Entity(std::slice::from_ref(entity))
            }
            Role::EntityDefinition => SiteKind::Entity(definitions),
            Role::Selection(name) => {
                scoped()?;
                owner = Some(unique_entity_definition(definitions, name)?);
                SiteKind::Fields {
                    associations_only: false,
                    entity_prefix: false,
                    bucket_count: false,
                }
            }
            Role::Associations => SiteKind::Fields {
                associations_only: true,
                entity_prefix: false,
                bucket_count: false,
            },
            suggestion @ (Role::Fields | Role::SimpleSort | Role::BucketSort) => {
                let path = field_paths(self.source, range, matches!(suggestion, Role::SimpleSort))
                    .find(|path| {
                        TextRange::at(path.start, TextSize::of(path.value))
                            .contains_inclusive(self.offset.into())
                    })?;
                let step = path.resolve_scoped_at(
                    definitions,
                    &self.entity,
                    &self.associations,
                    true,
                    self.offset,
                )?;
                owner = Some(step.definition);
                range = step.segment.range;
                SiteKind::Fields {
                    associations_only: step.segment.has_suffix,
                    entity_prefix: step.entity_prefix,
                    bucket_count: matches!(suggestion, Role::BucketSort)
                        && !step.segment.has_suffix
                        && range.start() == path.start,
                }
            }
        };
        Some(Site {
            definition: owner.or_else(scoped)?,
            range,
            kind,
        })
    }

    /// Resolve the existing token, never an empty completion position or a
    /// similarly named field on another entity.
    pub(crate) fn reference(&self) -> Option<Reference<'_>> {
        let Site {
            mut definition,
            range,
            kind,
        } = self.site()?;
        if !range.contains(self.offset.into()) {
            return None;
        }
        let name = self
            .source
            .get(usize::from(range.start())..usize::from(range.end()))?;
        let field =
            match kind {
                SiteKind::Names(..) | SiteKind::Typed(_) => return None,
                SiteKind::Entity(_) => {
                    definition = unique_entity_definition(&self.snapshot.definitions, name)?;
                    None
                }
                SiteKind::Fields {
                    bucket_count: true, ..
                } if name == "_count" => return None,
                SiteKind::Fields {
                    entity_prefix: true,
                    ..
                } if name == definition.name => None,
                SiteKind::Fields {
                    associations_only, ..
                } => Some(definition.fields.iter().find(|field| {
                    field.name == name && (!associations_only || field.association)
                })?),
            };
        let target = field.and_then(|field| association_target(&self.snapshot.definitions, field));
        Some(Reference {
            range,
            definition,
            field,
            target,
        })
    }

    pub(crate) fn live_lines(&self, path: &str) -> Option<&swlsp_syntax::LineIndex> {
        self.snapshot.live_lines(path)
    }
}

// Each association owns another complete set of criteria.
fn association_scope(mut steps: &[LiteralStep]) -> (Vec<String>, &[LiteralStep]) {
    let mut path = Vec::new();
    while let [LiteralStep::Key(key), LiteralStep::Key(name), rest @ ..] = steps
        && key == "associations"
    {
        path.push(name.clone());
        steps = rest;
    }
    (path, steps)
}

/// Simple sorts contain comma-separated paths with optional descending
/// markers. Completion, navigation and diagnostics all use these exact spans.
fn field_paths(
    source: &str,
    range: TextRange,
    simple_sort: bool,
) -> impl Iterator<Item = FieldPath<'_>> {
    FieldPath::in_source(source, range)
        .into_iter()
        .flat_map(move |path| {
            let mut start = path.start;
            path.value
                .split(move |ch| simple_sort && ch == ',')
                .map(move |part| {
                    let end = start + TextSize::of(part);
                    let value = if simple_sort {
                        let trimmed = part.trim_start();
                        trimmed.strip_prefix('-').unwrap_or(trimmed)
                    } else {
                        part
                    };
                    let path = FieldPath {
                        start: end - TextSize::of(value),
                        value: if simple_sort { value.trim_end() } else { value },
                    };
                    start = end + TextSize::from(1);
                    path
                })
        })
}
