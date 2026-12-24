//! DAL ownership of direct keys in app script writer payloads.
mod custom;

use std::collections::BTreeMap;
use std::sync::Arc;
use swlsp_extension::ExtensionIndexer;
use swlsp_lsp::{Context, SyntaxContext, TextDocument};
use swlsp_shopware_dal::{Definition, Field, association_target, unique_entity_definition};
use swlsp_syntax::{LineIndex, SyntaxNode};
use swlsp_twig::{
    HashKeyCompletion, LiteralProperty, LiteralResolver, LiteralStep, LiteralValue, WriterTarget,
    hash_key_completion_at, script_writer_payloads,
};

use crate::dal_criteria::{Catalog, ScriptReference, Snapshot};
use crate::script_xml::ScriptXml;

pub(crate) fn is_writer_script(document: &TextDocument) -> bool {
    document.uri.contains("scripts")
        && document.source().contains("writer")
        && swlsp_uriutil::path(&document.uri).is_ok_and(|path| swlsp_twig::is_script_path(&path))
}

pub(crate) struct ScriptWriter {
    pub catalog: Arc<Catalog>,
    pub extensions: Arc<ExtensionIndexer>,
    pub xml: Arc<ScriptXml>,
}

impl ScriptWriter {
    pub fn input_revision(&self) -> Option<u64> {
        Some(
            self.catalog
                .input_revision()?
                .wrapping_add(self.catalog.options.input_revision())
                .wrapping_add(self.extensions.app_revision())
                .wrapping_add(self.xml.revision()),
        )
    }

    pub fn snapshot<'a>(
        &self,
        ctx: &Context,
        document: &TextDocument,
        mut targets: impl Iterator<Item = &'a WriterTarget>,
    ) -> Option<WriterSnapshot> {
        let php = self.catalog.snapshot(ctx)?;
        let mut result = WriterSnapshot {
            php,
            custom: Vec::new(),
            live: None,
        };
        // A known PHP target needs no app or XML lookup.
        if targets.any(|t| !result.php.definitions.iter().any(|d| d.name == t.entity))
            && let Ok(path) = swlsp_uriutil::path(&document.uri)
            && let Ok(Some(app)) = self.extensions.find_app_for_file(&path)
            && let Ok(schema) = self.xml.custom_entities(&self.extensions, &app)
        {
            result.live = schema.live;
            result.custom = schema
                .entities
                .iter()
                .take_while(|_| !ctx.is_cancelled())
                .filter(|entity| !entity.fields.is_empty())
                .map(|entity| custom::definition(&schema.file, entity))
                .collect();
        }
        Some(result)
    }

    pub fn at(&self, ctx: &Context, syntax: &SyntaxContext, offset: u32) -> Option<WriterSite> {
        let document = syntax.document.as_ref()?;
        if ctx.is_cancelled() || !is_writer_script(document) {
            return None;
        }
        let root = syntax.root.as_ref()?;
        let position = hash_key_completion_at(root, offset)?;
        let (target, literals) = row_target(ctx, root, &position.hash)?;
        Some(WriterSite {
            snapshot: self.snapshot(ctx, document, std::iter::once(&target))?,
            position,
            target,
            literals,
        })
    }
}

pub(crate) fn row_target(
    ctx: &Context,
    root: &SyntaxNode,
    hash: &SyntaxNode,
) -> Option<(WriterTarget, LiteralResolver)> {
    let payloads = script_writer_payloads(root, || ctx.is_cancelled());
    let row = payloads.rows.into_iter().find(|row| row.hash == *hash)?;
    Some((row.target, payloads.literals))
}

pub(crate) struct WriterSnapshot {
    pub php: Arc<Snapshot>,
    custom: Vec<Definition>,
    live: Option<Arc<TextDocument>>,
}

impl WriterSnapshot {
    pub fn association(&self, field: &Field) -> Option<&Definition> {
        association_target(&self.php.definitions, field)
            .or_else(|| association_target(&self.custom, field))
    }

    pub fn owner(&self, target: &WriterTarget) -> Option<&Definition> {
        let mut definition = unique_entity_definition(&self.php.definitions, &target.entity)
            .or_else(|| unique_entity_definition(&self.custom, &target.entity))?;
        let mut path = target.path.iter();
        while let Some(step) = path.next() {
            let LiteralStep::Key(name) = step else {
                return None;
            };
            let field = definition.fields.iter().find(|f| f.name == *name)?;
            definition = self.association(field)?;
            if field.is_to_many() {
                // A collection's index or key (such as a translation locale)
                // selects a row. Only the keys inside that row are fields.
                path.next()?;
            }
        }
        // Incomplete definitions cannot establish which keys a delete accepts.
        definition
            .fields
            .iter()
            .any(|f| !target.delete || f.primary)
            .then_some(definition)
    }

    /// Shared by diagnostics, key completion and snippet validation. A
    /// nested association may receive its keys from an enclosing write.
    pub fn missing_inputs<'a>(
        &'a self,
        definition: &'a Definition,
        target: &WriterTarget,
        literals: &LiteralResolver,
        properties: &BTreeMap<String, LiteralProperty>,
        suggestions: &[String],
    ) -> Vec<&'a str> {
        if !target.path.is_empty() {
            return Vec::new();
        }
        let supplied =
            |name: &str| properties.contains_key(name) || suggestions.iter().any(|s| s == name);
        if target.delete {
            return definition
                .required_delete_keys()
                .filter(|key| !supplied(key))
                .collect();
        }
        let present = |name: &str| {
            supplied(name)
                && !properties
                    .get(name)
                    .and_then(|p| literals.resolve(p))
                    .is_some_and(|literal| matches!(literal.value, LiteralValue::Null))
        };
        if definition.generated_create_key().is_none_or(present) {
            return Vec::new();
        }
        let child = definition.inheritance_aware && (present("parentId") || present("parent"));
        definition.missing_create_fields(child, supplied, |field| self.association(field))
    }

    pub fn live_lines(&self, path: &str) -> Option<&LineIndex> {
        if self.custom.first().is_some_and(|d| d.file == path) {
            return self.live.as_ref().map(|doc| doc.line_index());
        }
        self.php.live_lines(path)
    }
}

pub(crate) fn writable(field: &Field, delete: bool) -> bool {
    if delete {
        field.primary
    } else {
        !field.computed && !field.runtime
    }
}

pub(crate) struct WriterSite {
    pub snapshot: WriterSnapshot,
    pub position: HashKeyCompletion,
    pub target: WriterTarget,
    pub literals: LiteralResolver,
}

impl WriterSite {
    pub fn reference(&self, source: &str, offset: u32) -> Option<ScriptReference<'_>> {
        let range = self.position.range;
        if !range.contains(offset.into()) || self.position.insert_value {
            return None;
        }
        let name = source.get(usize::from(range.start())..usize::from(range.end()))?;
        let definition = self.snapshot.owner(&self.target)?;
        let field = definition.fields.iter().find(|field| field.name == name)?;
        Some(ScriptReference {
            range,
            definition,
            field: Some(field),
            target: self.snapshot.association(field),
        })
    }
}
