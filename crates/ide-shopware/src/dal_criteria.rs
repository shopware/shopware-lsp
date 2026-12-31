//! Resolve literal paths against the same live DAL catalog across languages.
pub(crate) mod check;
pub(crate) mod choices;
pub(crate) mod filter;
pub(crate) mod observer;
pub(crate) mod options;
pub(crate) mod php;
mod snapshot;
pub(crate) use snapshot::{Catalog, Snapshot};

use crate::script_criteria::ScriptCriteria;
use std::sync::Arc;
use swlsp_admin::AdminComponentIndexer;
use swlsp_language::LanguageId;
use swlsp_lsp::{Context, SyntaxContext};
use swlsp_shopware_dal::{
    Definition, Field, FieldResolution, FieldSegment, Index, JsFieldReferenceKind,
    PhpFieldReference, follow_associations, is_php_filter_name, js_criteria_root_with,
    js_field_path, php_field_reference, unique_entity_definition,
};
use swlsp_syntax::TextRange;

pub(crate) struct ScriptReference<'a> {
    pub(crate) range: TextRange,
    pub(crate) definition: &'a Definition,
    pub(crate) field: Option<&'a Field>,
    pub(crate) target: Option<&'a Definition>,
}

impl ScriptReference<'_> {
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

pub(crate) fn scoped_definition<'a>(
    definitions: &'a [Definition],
    entity: &str,
    associations: &[String],
) -> Option<&'a Definition> {
    follow_associations(
        definitions,
        unique_entity_definition(definitions, entity)?,
        associations,
    )
}

/// How many `Component.extend` parents are followed.
const MAX_PARENTS: usize = 4;

#[derive(Clone)]
pub(crate) struct CriteriaEntities {
    pub(crate) catalog: Arc<Catalog>,
    pub(crate) repositories: Option<Arc<crate::php_repository::RepositoryResolver>>,
    pub(crate) admin: Option<Arc<AdminComponentIndexer>>,
    pub(crate) scripts: Option<Arc<ScriptCriteria>>,
    pub(crate) writer: Option<Arc<crate::script_writer::ScriptWriter>>,
    pub(crate) versions: swlsp_shopware::SupportedVersions,
}

pub(crate) struct Fields<'d, 's> {
    pub snapshot: &'d Snapshot,
    resolution: FieldResolution<'s, 'd>,
    pub segment: FieldSegment<'s>,
    pub associations_only: bool,
}

impl<'d> Fields<'d, '_> {
    pub fn owner(&self) -> Option<&'d Definition> {
        Some(self.resolution.step()?.definition)
    }

    pub fn entity_prefix(&self) -> Option<&'d Definition> {
        let step = self.resolution.step()?;
        step.entity_prefix.then_some(step.definition)
    }

    pub fn matches<'a>(
        &'a self,
        ctx: &'a Context,
    ) -> impl Iterator<Item = (&'d Definition, &'d Field)> + 'a {
        // A partially indexed project can still offer matches by field name.
        // A known invalid prefix must not jump to unrelated declarations.
        let global = match self.resolution {
            FieldResolution::UnknownRoot => self.snapshot.definitions.as_slice(),
            _ => &[],
        };
        let scoped = self
            .resolution
            .step()
            .and_then(|step| Some((step.definition, step.field?)));
        scoped
            .into_iter()
            .chain(
                global
                    .iter()
                    .take_while(|_| !ctx.is_cancelled())
                    .flat_map(move |definition| {
                        definition
                            .fields
                            .iter()
                            .filter(move |field| field.name == self.segment.name)
                            .map(move |field| (definition, field))
                    }),
            )
            .filter(move |(_, field)| !self.associations_only || field.association)
    }
}

impl CriteriaEntities {
    pub(crate) fn new(index: Arc<Index>) -> Self {
        Self {
            catalog: Arc::new(Catalog::new(index, None)),
            repositories: None,
            admin: None,
            scripts: None,
            writer: None,
            versions: Default::default(),
        }
    }

    /// Share navigation and hover across criteria paths and payload keys.
    pub(crate) fn with_script_reference<T>(
        &self,
        ctx: &Context,
        syntax: &SyntaxContext,
        offset: u32,
        resolve: impl FnOnce(ScriptReference<'_>, Option<&swlsp_syntax::LineIndex>) -> Option<T>,
    ) -> Option<T> {
        if let Some(writer) = self
            .writer
            .as_ref()
            .and_then(|writer| writer.at(ctx, syntax, offset))
        {
            let reference = writer.reference(syntax.source(), offset)?;
            let lines = writer.snapshot.live_lines(reference.declaration().0);
            return resolve(reference, lines);
        }
        let criteria = self.scripts.as_ref()?.at(ctx, syntax, offset)?;
        let reference = criteria.reference()?;
        let lines = criteria.live_lines(reference.declaration().0);
        resolve(reference, lines)
    }

    pub(crate) fn index(&self) -> &Index {
        &self.catalog.index
    }

    /// Keep the syntax and the definition snapshot alive for the whole request.
    pub(crate) fn with_fields<T>(
        &self,
        ctx: &Context,
        syntax: &SyntaxContext,
        offset: u32,
        completion: bool,
        visit: impl FnOnce(Fields<'_, '_>) -> T,
    ) -> Option<T> {
        if ctx.is_cancelled() {
            return None;
        }
        let node = syntax.node.as_ref()?;
        let mut php_scopes = None;
        let (path, association, root) = if syntax.language == Some(LanguageId::Php) {
            let (path, reference) = php_field_reference(syntax.source(), node)?;
            let scopes = php::Scopes::new(
                syntax.root.as_ref()?,
                syntax.document.as_deref()?,
                self.repositories.as_deref(),
            );
            if !reference.accepts_filter(|class| {
                is_php_filter_name(class) || php::is_dal_filter(&scopes.names, class)
            }) {
                return None;
            }
            let association = reference == PhpFieldReference::Association;
            php_scopes = Some((scopes, reference));
            (path, association, None)
        } else {
            let (path, kind) = js_field_path(syntax.source(), node)?;
            let root = self.js_root(node);
            (path, kind == JsFieldReferenceKind::Association, root)
        };
        let segment = path.segment_at(offset)?;
        let snapshot = self.catalog.snapshot(ctx)?;
        let definitions = &snapshot.definitions;
        let resolution = if let Some(root) = root {
            root.field_at(definitions, path, offset)
                .map_or(FieldResolution::Unresolved, FieldResolution::Scoped)
        } else if let Some((mut scopes, reference)) = php_scopes {
            let scope = scopes.resolve(ctx, node, &reference, definitions);
            if let Some(scope) = scope.as_ref().filter(|scope| {
                scope.repository.confirmed || (completion && !path.value.contains('.'))
            }) {
                scope
                    .owner(definitions)
                    .and_then(|owner| {
                        path.resolve_at(definitions, owner, scope.allow_entity_prefix, offset)
                    })
                    .map_or(FieldResolution::Unresolved, FieldResolution::Scoped)
            } else if matches!(reference, PhpFieldReference::Filter(_)) {
                path.unscoped_at(definitions, offset, || ctx.is_cancelled())
            } else {
                if scope.is_none() && !scopes.is_criteria_receiver(node, completion) {
                    return None;
                }
                path.unscoped_relative_at(definitions, offset, || ctx.is_cancelled())
            }
        } else {
            path.unscoped_at(definitions, offset, || ctx.is_cancelled())
        };
        if ctx.is_cancelled()
            || (syntax.language == Some(LanguageId::Php)
                && segment.range.start() != path.start
                && resolution.step().is_none())
        {
            return None;
        }
        Some(visit(Fields {
            snapshot: &snapshot,
            resolution,
            segment,
            associations_only: association || segment.has_suffix,
        }))
    }

    pub(crate) fn js_root(
        &self,
        node: &swlsp_syntax::SyntaxNode,
    ) -> Option<swlsp_shopware_dal::CriteriaRoot> {
        js_criteria_root_with(node, &|component, member| self.inherited(component, member))
    }

    /// The entity the member `member` of `component` is searched on, read
    /// from the files that register the component or its parents.
    fn inherited(&self, component: &str, member: &str) -> Option<String> {
        let admin = self.admin.as_deref()?;
        let mut name = component.to_owned();
        for _ in 0..MAX_PARENTS {
            let registrations = admin.get_component(&name).ok()?;
            for registration in &registrations {
                for file in [&registration.definition_path, &registration.file_path] {
                    if file.is_empty() {
                        continue;
                    }
                    if let Ok(Some(entity)) = self.index().criteria_member_entity(file, member) {
                        return Some(entity);
                    }
                }
            }
            name = registrations
                .iter()
                .map(|registration| registration.extends_component.as_str())
                .find(|parent| !parent.is_empty() && *parent != name)?
                .to_owned();
        }
        None
    }
}
