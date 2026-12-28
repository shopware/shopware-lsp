use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use swlsp_store::{
    DataIndexer, Error, Indexer, Mutation, ParsedFile, Prepared, PreparingIndexer, Result, Store,
    TransactionalClearer, TransactionalRemover,
};
use swlsp_syntax::{LineIndex, SyntaxNode};
use swlsp_uriutil::filepath;

use crate::callables::{
    CallCatalog, CallUsage, Callable, CallableCatalog, CallableKind, analyze_callables,
    module_namespaces,
};
use crate::classes::{class_declarations, class_usages};
use crate::model::{ByteRange, ClassCatalog, ClassOccurrence, SourcePosition};
use crate::selectors::{generated_classes, matches_generated};
use crate::variable_scopes::{VariableTarget, resolve_variables};
use crate::variables::{
    VariableCatalog, VariableOccurrence, VariableOccurrenceKind, normalize_variable_name,
    theme_variables,
};

/// Static CSS class declarations and usages, the patterns of generated
/// classes, global SCSS variables (with those
/// of the theme configuration) and their usages, and the definitions and calls
/// of SCSS mixins and functions, keyed by name.
pub struct Index {
    declarations: DataIndexer<ClassCatalog>,
    usages: DataIndexer<ClassCatalog>,
    generated: DataIndexer<ClassCatalog>,
    variables: DataIndexer<VariableCatalog>,
    variable_usages: DataIndexer<VariableCatalog>,
    callables: DataIndexer<CallableCatalog>,
    callable_usages: DataIndexer<CallCatalog>,
}

#[derive(Default)]
struct PreparedStyles {
    declarations: Vec<ClassOccurrence>,
    usages: Vec<ClassOccurrence>,
    generated: Vec<ClassOccurrence>,
    variable_declarations: Vec<VariableOccurrence>,
    variable_usages: Vec<VariableOccurrence>,
    callables: Vec<Callable>,
    callable_usages: Vec<CallUsage>,
    selected: bool,
}

fn join(results: impl IntoIterator<Item = Result<()>>) -> Result<()> {
    match Error::join(results.into_iter().filter_map(Result::err)) {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// The declarations and usages in one file of variables other files can see.
fn shared_variables(
    path: &str,
    root: &SyntaxNode,
    lines: &LineIndex,
) -> (Vec<VariableOccurrence>, Vec<VariableOccurrence>) {
    let built_in: Vec<String> = module_namespaces(root)
        .into_iter()
        .filter(|(_, url)| url.starts_with("sass:"))
        .filter_map(|(namespace, _)| namespace)
        .collect();
    resolve_variables(path, root)
        .variables
        .into_iter()
        .filter(|variable| match &variable.target {
            VariableTarget::Global | VariableTarget::Configured { .. } => true,
            VariableTarget::Local(_) => false,
            VariableTarget::Member { namespace } => !built_in.contains(namespace),
        })
        .map(|variable| {
            let mut occurrence = variable.occurrence;
            (occurrence.start, occurrence.end) = source_positions(lines, occurrence.range);
            occurrence
        })
        .partition(|occurrence| occurrence.kind == VariableOccurrenceKind::GlobalDeclaration)
}

fn source_positions(lines: &LineIndex, range: ByteRange) -> (SourcePosition, SourcePosition) {
    let position = |offset: u32| {
        let (line, character) = lines.position_utf16(offset);
        SourcePosition { line, character }
    };
    (position(range.start), position(range.end))
}

impl Index {
    pub fn new(config_dir: impl AsRef<Path>, store: Option<&Store>) -> Result<Self> {
        let db = config_dir.as_ref().join("styles.db");
        let declarations = DataIndexer::repository(&db, "style.class_declarations", store)?;
        let usages = match DataIndexer::repository(&db, "style.class_usages", store) {
            Ok(usages) => usages,
            Err(error) => {
                let _ = declarations.close();
                return Err(error);
            }
        };
        let variables = match DataIndexer::repository(&db, "style.variable_declarations", store) {
            Ok(variables) => variables,
            Err(error) => {
                let _ = declarations.close();
                let _ = usages.close();
                return Err(error);
            }
        };
        let variable_usages = match DataIndexer::repository(&db, "style.variable_usages", store) {
            Ok(usages) => usages,
            Err(error) => {
                let _ = declarations.close();
                let _ = usages.close();
                let _ = variables.close();
                return Err(error);
            }
        };
        let callables = match DataIndexer::repository(&db, "style.callable_definitions", store) {
            Ok(definitions) => definitions,
            Err(error) => {
                let _ = declarations.close();
                let _ = usages.close();
                let _ = variables.close();
                let _ = variable_usages.close();
                return Err(error);
            }
        };
        let callable_usages = match DataIndexer::repository(&db, "style.callable_usages", store) {
            Ok(usages) => usages,
            Err(error) => {
                let _ = declarations.close();
                let _ = usages.close();
                let _ = variables.close();
                let _ = variable_usages.close();
                let _ = callables.close();
                return Err(error);
            }
        };
        let generated = match DataIndexer::repository(&db, "style.generated_classes", store) {
            Ok(generated) => generated,
            Err(error) => {
                let _ = declarations.close();
                let _ = usages.close();
                let _ = variables.close();
                let _ = variable_usages.close();
                let _ = callables.close();
                let _ = callable_usages.close();
                return Err(error);
            }
        };
        Ok(Self {
            declarations,
            usages,
            generated,
            variables,
            variable_usages,
            callables,
            callable_usages,
        })
    }

    fn prepare_styles(&self, file: &ParsedFile) -> Result<PreparedStyles> {
        let extension = file.extension();
        let is_theme_config = filepath::base(file.path()).eq_ignore_ascii_case("theme.json");
        let mut prepared = PreparedStyles {
            selected: matches!(extension, ".scss" | ".twig" | ".html" | ".vue") || is_theme_config,
            ..PreparedStyles::default()
        };
        if !prepared.selected {
            return Ok(prepared);
        }
        let Some(tree) = file.syntax_tree() else {
            return Ok(prepared);
        };
        let root = tree.root();
        let lines = file.line_index();
        if matches!(extension, ".scss" | ".vue") {
            prepared.declarations = class_declarations(file.path(), &root);
            for occurrence in &mut prepared.declarations {
                (occurrence.start, occurrence.end) = source_positions(lines, occurrence.range);
            }
            prepared.generated = generated_classes(file.path(), &root);
            for occurrence in &mut prepared.generated {
                (occurrence.start, occurrence.end) = source_positions(lines, occurrence.range);
            }
            let analysis = analyze_callables(file.path(), &root);
            prepared.callables = analysis.definitions;
            for definition in &mut prepared.callables {
                (definition.start, definition.end) = source_positions(lines, definition.range);
            }
            prepared.callable_usages = analysis.calls.into_iter().map(|call| call.usage).collect();
            for usage in &mut prepared.callable_usages {
                (usage.start, usage.end) = source_positions(lines, usage.range);
            }
            (prepared.variable_declarations, prepared.variable_usages) =
                shared_variables(file.path(), &root, lines);
        }
        if is_theme_config {
            let fields = swlsp_theme::parse_theme_config_tree(tree, lines, file.path())
                .map_err(|error| Error::msg(error.to_string()))?;
            prepared.variable_declarations = theme_variables(&fields);
        }
        if matches!(extension, ".twig" | ".html" | ".vue" | ".scss") {
            prepared.usages = class_usages(file.path(), &root);
            for occurrence in &mut prepared.usages {
                (occurrence.start, occurrence.end) = source_positions(lines, occurrence.range);
            }
        }
        Ok(prepared)
    }

    /// Declarations of class `name`, sorted by file and offset.
    pub fn declarations(&self, name: &str) -> Result<Vec<ClassOccurrence>> {
        if name.is_empty() {
            return Ok(Vec::new());
        }
        Ok(flatten_catalogs(&self.declarations.get_values_view(name)?))
    }

    /// Every class and placeholder declaration, sorted by file and offset.
    pub fn all_declarations(&self) -> Result<Vec<ClassOccurrence>> {
        Ok(flatten_catalogs(&self.declarations.get_all_values_view()?))
    }

    /// The selectors that generate class `name`, or whose caller decides
    /// about it, sorted by file and offset. Their names are patterns.
    pub fn generated_declarations(&self, name: &str) -> Result<Vec<ClassOccurrence>> {
        let catalogs = self.generated.get_all_values_view()?;
        let matching: Vec<ClassCatalog> = catalogs
            .iter()
            .filter(|catalog| matches_generated(&catalog.name, name))
            .cloned()
            .collect();
        Ok(flatten_catalogs(&matching))
    }

    /// Markup usages of class `name` and the `@extend` rules naming it, sorted by file and offset.
    pub fn usages(&self, name: &str) -> Result<Vec<ClassOccurrence>> {
        if name.is_empty() {
            return Ok(Vec::new());
        }
        Ok(flatten_catalogs(&self.usages.get_values_view(name)?))
    }

    /// Global declarations of variable `name` (Sass-normalized).
    pub fn variable_declarations(&self, name: &str) -> Result<Vec<VariableOccurrence>> {
        if name.is_empty() {
            return Ok(Vec::new());
        }
        Ok(flatten_variables(
            &self
                .variables
                .get_values_view(&normalize_variable_name(name))?,
        ))
    }

    /// Every global declaration, sorted by file and offset.
    pub fn all_variable_declarations(&self) -> Result<Vec<VariableOccurrence>> {
        Ok(flatten_variables(&self.variables.get_all_values_view()?))
    }

    /// Usages of the global variable `name` (Sass-normalized), sorted by file
    /// and offset.
    pub fn variable_usages(&self, name: &str) -> Result<Vec<VariableOccurrence>> {
        if name.is_empty() {
            return Ok(Vec::new());
        }
        Ok(flatten_variables(
            &self
                .variable_usages
                .get_values_view(&normalize_variable_name(name))?,
        ))
    }

    /// Whether a declaration exists outside `excluded_path`. Excluding the
    /// current document lets an unsaved removal win over its stale on-disk
    /// index entry.
    pub fn has_variable_declaration(&self, name: &str, excluded_path: &str) -> Result<bool> {
        if name.is_empty() {
            return Ok(false);
        }
        let catalogs = self
            .variables
            .get_values_view(&normalize_variable_name(name))?;
        let excluded = filepath::clean(excluded_path);
        Ok(catalogs
            .iter()
            .any(|catalog| excluded == "." || filepath::clean(&catalog.file) != excluded))
    }

    /// Definitions of the mixin or function `name` (Sass-normalized), sorted
    /// by file and offset.
    pub fn callable_definitions(&self, kind: CallableKind, name: &str) -> Result<Vec<Callable>> {
        if name.is_empty() {
            return Ok(Vec::new());
        }
        let catalogs = self
            .callables
            .get_values_view(&normalize_variable_name(name))?;
        Ok(flatten_callables(kind, &catalogs))
    }

    /// Every definition of `kind`, sorted by file and offset.
    pub fn all_callable_definitions(&self, kind: CallableKind) -> Result<Vec<Callable>> {
        Ok(flatten_callables(
            kind,
            &self.callables.get_all_values_view()?,
        ))
    }

    /// Includes of the mixin or calls of the function `name`
    /// (Sass-normalized), sorted by file and offset.
    pub fn callable_usages(&self, kind: CallableKind, name: &str) -> Result<Vec<CallUsage>> {
        if name.is_empty() {
            return Ok(Vec::new());
        }
        let catalogs = self
            .callable_usages
            .get_values_view(&normalize_variable_name(name))?;
        let mut result: Vec<CallUsage> = catalogs
            .iter()
            .flat_map(|catalog| &catalog.usages)
            .filter(|usage| usage.kind == kind)
            .cloned()
            .collect();
        result.sort_by(|left, right| {
            (&left.file, left.range.start).cmp(&(&right.file, right.range.start))
        });
        Ok(result)
    }

    /// Every file with a global variable, a mixin or a function in it, be it
    /// a declaration or a usage, sorted.
    pub fn stylesheets(&self) -> Result<BTreeSet<String>> {
        let mut result = BTreeSet::new();
        for variables in [&self.variables, &self.variable_usages] {
            let catalogs = variables.get_all_values_view()?;
            result.extend(catalogs.iter().map(|catalog| catalog.file.clone()));
        }
        let definitions = self.callables.get_all_values_view()?;
        result.extend(definitions.iter().map(|catalog| catalog.file.clone()));
        let usages = self.callable_usages.get_all_values_view()?;
        result.extend(usages.iter().map(|catalog| catalog.file.clone()));
        Ok(result)
    }

    /// The class declaration repository (diagnostics and tests).
    pub fn declaration_repository(&self) -> &DataIndexer<ClassCatalog> {
        &self.declarations
    }

    /// The class usage repository (diagnostics and tests).
    pub fn usage_repository(&self) -> &DataIndexer<ClassCatalog> {
        &self.usages
    }

    /// The variable declaration repository (diagnostics and tests).
    pub fn variable_repository(&self) -> &DataIndexer<VariableCatalog> {
        &self.variables
    }

    fn remove(&self, paths: &[String], mutation: Option<&Mutation>) -> Result<()> {
        join([
            self.declarations
                .batch_delete_by_file_paths_in(mutation, paths),
            self.usages.batch_delete_by_file_paths_in(mutation, paths),
            self.generated
                .batch_delete_by_file_paths_in(mutation, paths),
            self.variables
                .batch_delete_by_file_paths_in(mutation, paths),
            self.variable_usages
                .batch_delete_by_file_paths_in(mutation, paths),
            self.callables
                .batch_delete_by_file_paths_in(mutation, paths),
            self.callable_usages
                .batch_delete_by_file_paths_in(mutation, paths),
        ])
    }

    fn clear_all(&self, mutation: Option<&Mutation>) -> Result<()> {
        join([
            self.declarations.clear_in(mutation),
            self.usages.clear_in(mutation),
            self.generated.clear_in(mutation),
            self.variables.clear_in(mutation),
            self.variable_usages.clear_in(mutation),
            self.callables.clear_in(mutation),
            self.callable_usages.clear_in(mutation),
        ])
    }
}

/// Groups occurrences by name in source order.
fn class_catalogs(path: &str, occurrences: &[ClassOccurrence]) -> BTreeMap<String, ClassCatalog> {
    let mut catalogs: BTreeMap<String, ClassCatalog> = BTreeMap::new();
    for occurrence in occurrences
        .iter()
        .filter(|occurrence| !occurrence.name.is_empty())
    {
        let catalog = catalogs
            .entry(occurrence.name.clone())
            .or_insert_with(|| ClassCatalog {
                name: occurrence.name.clone(),
                file: path.to_owned(),
                occurrences: Vec::new(),
            });
        catalog.occurrences.push(occurrence.clone());
    }
    catalogs
}

/// Groups variable occurrences by normalized name in source order.
fn variable_catalogs(
    path: &str,
    occurrences: &[VariableOccurrence],
) -> BTreeMap<String, VariableCatalog> {
    let mut catalogs: BTreeMap<String, VariableCatalog> = BTreeMap::new();
    for occurrence in occurrences {
        let name = normalize_variable_name(&occurrence.name);
        if name.is_empty() {
            continue;
        }
        let catalog = catalogs
            .entry(name.clone())
            .or_insert_with(|| VariableCatalog {
                name,
                file: path.to_owned(),
                occurrences: Vec::new(),
            });
        catalog.occurrences.push(occurrence.clone());
    }
    catalogs
}

/// Groups mixin and function definitions by normalized name in source order.
fn callable_catalogs(path: &str, definitions: &[Callable]) -> BTreeMap<String, CallableCatalog> {
    let mut catalogs: BTreeMap<String, CallableCatalog> = BTreeMap::new();
    for definition in definitions {
        let name = normalize_variable_name(&definition.name);
        let catalog = catalogs
            .entry(name.clone())
            .or_insert_with(|| CallableCatalog {
                name,
                file: path.to_owned(),
                definitions: Vec::new(),
            });
        catalog.definitions.push(definition.clone());
    }
    catalogs
}

/// Groups includes and function calls by normalized name in source order.
fn call_catalogs(path: &str, usages: &[CallUsage]) -> BTreeMap<String, CallCatalog> {
    let mut catalogs: BTreeMap<String, CallCatalog> = BTreeMap::new();
    for usage in usages {
        let name = normalize_variable_name(&usage.name);
        let catalog = catalogs.entry(name.clone()).or_insert_with(|| CallCatalog {
            name,
            file: path.to_owned(),
            usages: Vec::new(),
        });
        catalog.usages.push(usage.clone());
    }
    catalogs
}

fn flatten_callables(kind: CallableKind, catalogs: &[CallableCatalog]) -> Vec<Callable> {
    let mut result: Vec<Callable> = catalogs
        .iter()
        .flat_map(|catalog| &catalog.definitions)
        .filter(|definition| definition.kind == kind)
        .cloned()
        .collect();
    result.sort_by(|left, right| {
        (&left.file, left.range.start).cmp(&(&right.file, right.range.start))
    });
    result
}

fn flatten_catalogs(catalogs: &[ClassCatalog]) -> Vec<ClassOccurrence> {
    let mut result: Vec<ClassOccurrence> = catalogs
        .iter()
        .flat_map(|catalog| catalog.occurrences.iter().cloned())
        .collect();
    result.sort_by(|left, right| {
        (&left.file, left.range.start).cmp(&(&right.file, right.range.start))
    });
    result
}

fn flatten_variables(catalogs: &[VariableCatalog]) -> Vec<VariableOccurrence> {
    let mut result: Vec<VariableOccurrence> = catalogs
        .iter()
        .flat_map(|catalog| catalog.occurrences.iter().cloned())
        .collect();
    result.sort_by(|left, right| {
        (&left.file, left.range.start).cmp(&(&right.file, right.range.start))
    });
    result
}

impl Indexer for Index {
    fn id(&self) -> &str {
        "style.classes"
    }

    fn index(&self, file: &ParsedFile) -> Result<()> {
        let prepared = self.prepare(file)?;
        self.index_prepared(file, prepared.as_ref())
    }

    fn removed_files(&self, paths: &[String]) -> Result<()> {
        self.remove(paths, None)
    }

    fn close(&self) -> Result<()> {
        join([
            self.declarations.close(),
            self.usages.close(),
            self.generated.close(),
            self.variables.close(),
            self.variable_usages.close(),
            self.callables.close(),
            self.callable_usages.close(),
        ])
    }

    fn clear(&self) -> Result<()> {
        self.clear_all(None)
    }

    fn as_preparing(&self) -> Option<&dyn PreparingIndexer> {
        Some(self)
    }

    fn as_transactional_remover(&self) -> Option<&dyn TransactionalRemover> {
        Some(self)
    }

    fn as_transactional_clearer(&self) -> Option<&dyn TransactionalClearer> {
        Some(self)
    }
}

impl PreparingIndexer for Index {
    fn prepare(&self, file: &ParsedFile) -> Result<Option<Prepared>> {
        Ok(Some(Box::new(self.prepare_styles(file)?)))
    }

    fn index_prepared(&self, file: &ParsedFile, prepared: Option<&Prepared>) -> Result<()> {
        let Some(prepared) = prepared.and_then(|value| value.downcast_ref::<PreparedStyles>())
        else {
            return Ok(());
        };
        if !prepared.selected {
            return Ok(());
        }
        let path = file.path();
        let mutation = file.mutation();
        self.declarations.batch_save_items_in(
            mutation,
            [(path, &class_catalogs(path, &prepared.declarations))],
        )?;
        self.usages
            .batch_save_items_in(mutation, [(path, &class_catalogs(path, &prepared.usages))])?;
        self.generated.batch_save_items_in(
            mutation,
            [(path, &class_catalogs(path, &prepared.generated))],
        )?;
        self.variables.batch_save_items_in(
            mutation,
            [(
                path,
                &variable_catalogs(path, &prepared.variable_declarations),
            )],
        )?;
        self.variable_usages.batch_save_items_in(
            mutation,
            [(path, &variable_catalogs(path, &prepared.variable_usages))],
        )?;
        self.callables.batch_save_items_in(
            mutation,
            [(path, &callable_catalogs(path, &prepared.callables))],
        )?;
        self.callable_usages.batch_save_items_in(
            mutation,
            [(path, &call_catalogs(path, &prepared.callable_usages))],
        )
    }
}

impl TransactionalRemover for Index {
    fn removed_files_in(&self, paths: &[String], mutation: &Mutation) -> Result<()> {
        self.remove(paths, Some(mutation))
    }
}

impl TransactionalClearer for Index {
    fn clear_in(&self, mutation: &Mutation) -> Result<()> {
        self.clear_all(Some(mutation))
    }
}

/// Advanced by every committed change to the indexed class declarations,
/// usages, variables, mixins and functions.
impl swlsp_store::Revisioned for Index {
    fn revision(&self) -> u64 {
        self.declarations.revision()
            + self.usages.revision()
            + self.generated.revision()
            + self.variables.revision()
            + self.variable_usages.revision()
            + self.callables.revision()
            + self.callable_usages.revision()
    }
}

#[cfg(test)]
mod tests;
