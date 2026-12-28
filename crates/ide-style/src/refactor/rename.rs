//! Rename of SCSS variables, parameters, mixins and functions.
//!
//! Sass has no error for most broken names: an unknown function stays CSS and
//! a captured variable has another value. So the edits come from the live
//! text of every stylesheet, not from index positions, and a rename that would
//! change what a name means is refused with the reason.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use swlsp_lsp::{
    BoxError, Context, ProviderResult, RenameProvider, RenameRequest, TextDocument, WeakServer,
};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_scss::query;
use swlsp_parser_scss::syntax::{
    SCSS_AT_RULE, TK_BLOCK_COMMENT, TK_DOUBLE_QUOTED_STRING, TK_SINGLE_QUOTED_STRING,
};
use swlsp_style::{
    ByteRange, Callable, CallableKind, Index, StyleArea, VariableOccurrenceKind, VariableTarget,
    is_native_function, normalize_variable_name, shares_style_area,
};
use swlsp_syntax::SyntaxNode;
use swlsp_syntax::rowan::NodeOrToken;
use swlsp_uriutil::filepath;

use crate::callables::DocumentCallables;
use crate::modules::{ModuleSource, is_same_file, touches};
use crate::refactor::{lower_ext, protocol_range};
use crate::variables::DocumentVariables;

pub struct ScssRenameProvider {
    index: Option<Arc<Index>>,
    project_root: String,
    server: Option<WeakServer>,
}

impl ScssRenameProvider {
    pub fn new(
        project_root: impl Into<String>,
        index: Option<Arc<Index>>,
        server: Option<WeakServer>,
    ) -> Self {
        Self {
            index,
            project_root: project_root.into(),
            server,
        }
    }
}

impl RenameProvider for ScssRenameProvider {
    fn rename(
        &self,
        ctx: &Context,
        request: &RenameRequest,
    ) -> ProviderResult<Option<protocol::WorkspaceEdit>> {
        let (Some(index), Some(document)) = (&self.index, &request.syntax.document) else {
            return Ok(None);
        };
        let Ok(path) = swlsp_uriutil::path(&request.params.text_document.uri) else {
            return Ok(None);
        };
        if !is_stylesheet(&path) {
            return Ok(None);
        }
        let Some(current) = Sheet::new(index, path, document.clone()) else {
            return Ok(None);
        };
        let position = request.params.position;
        let offset = document
            .line_index()
            .offset_utf16(position.line, position.character);
        let Some(target) = target_at(&current, offset) else {
            return Ok(None);
        };
        let rename = Rename {
            ctx,
            index,
            project_root: &self.project_root,
            server: self.server.as_ref(),
            new_name: new_name(&target, &request.params.new_name)?,
            current,
        };
        if rename.new_name == target.name() {
            return Ok(Some(protocol::WorkspaceEdit::default()));
        }
        rename.run(&target).map(Some)
    }
}

/// What the name under the cursor stands for.
#[derive(Debug)]
enum Target {
    /// A variable every imported stylesheet shares.
    Global(String),
    /// A variable only the open document can see.
    Local(String, VariableTarget),
    Parameter {
        kind: CallableKind,
        callable: String,
        name: String,
        /// The parameter in the open document, `None` for the name of an
        /// argument.
        local: Option<VariableTarget>,
    },
    Callable(CallableKind, String),
}

impl Target {
    fn name(&self) -> &str {
        match self {
            Self::Global(name)
            | Self::Local(name, _)
            | Self::Parameter { name, .. }
            | Self::Callable(_, name) => name,
        }
    }

    fn label(&self, name: &str) -> String {
        match self {
            Self::Callable(kind, _) => callable_label(*kind, name),
            _ => format!("${name}"),
        }
    }
}

fn callable_label(kind: CallableKind, name: &str) -> String {
    match kind {
        CallableKind::Mixin => format!("@mixin {name}"),
        CallableKind::Function => format!("@function {name}"),
    }
}

fn is_stylesheet(path: &str) -> bool {
    matches!(lower_ext(path).as_str(), ".scss" | ".vue")
}

fn same_name(left: &str, right: &str) -> bool {
    normalize_variable_name(left) == normalize_variable_name(right)
}

/// The new name without a `$`, which may be typed or not.
fn new_name(target: &Target, name: &str) -> Result<String, BoxError> {
    let mut name = name.trim();
    if !matches!(target, Target::Callable(..)) {
        name = name.strip_prefix('$').unwrap_or(name);
    }
    let is_start = |char: char| char.is_ascii_alphabetic() || char == '_' || !char.is_ascii();
    let valid = name.trim_start_matches('-').starts_with(is_start)
        && name
            .chars()
            .all(|char| is_start(char) || char == '-' || char.is_ascii_digit());
    if !valid {
        return Err(format!("{name:?} is not a valid name in Sass").into());
    }
    Ok(name.to_owned())
}

/// One stylesheet as it is now, saved or not.
struct Sheet<'a> {
    path: String,
    document: Arc<TextDocument>,
    root: SyntaxNode,
    index: &'a Index,
}

impl<'a> Sheet<'a> {
    fn new(index: &'a Index, path: String, document: Arc<TextDocument>) -> Option<Self> {
        Some(Self {
            root: document.root()?,
            path,
            document,
            index,
        })
    }

    fn variables(&self) -> DocumentVariables<'_> {
        DocumentVariables::new(self.index, &self.path, &self.root)
    }

    fn callables(&self) -> DocumentCallables<'_> {
        DocumentCallables::new(self.index, &self.path, &self.root)
    }

    fn text(&self, range: ByteRange) -> &str {
        &self.document.source()[range.start as usize..range.end as usize]
    }

    fn uses_administration(&self) -> bool {
        StyleArea::of(&self.path) == Some(StyleArea::Administration)
    }

    /// The occurrences of the global variable `name`.
    fn global_variable(&self, name: &str) -> Occurrences {
        let variables = self.variables();
        let mut result = Occurrences::default();
        for variable in &variables.resolution.variables {
            if !same_name(&variable.occurrence.name, name)
                || matches!(
                    variables.source(&variable.target),
                    None | Some(ModuleSource::BuiltIn)
                )
            {
                continue;
            }
            result.declares |= variable.declares;
            let range = variable.occurrence.range;
            result
                .names
                .push(ByteRange::new(range.start + 1, range.end));
        }
        result
    }

    /// The occurrences of a variable of this document alone.
    fn local_variable(&self, target: &VariableTarget) -> Vec<ByteRange> {
        self.variables()
            .resolution
            .variables
            .iter()
            .filter(|variable| variable.target == *target)
            .map(|variable| variable.occurrence.range)
            .map(|range| ByteRange::new(range.start + 1, range.end))
            .collect()
    }

    /// The definitions and calls of a mixin or function.
    fn callable(&self, kind: CallableKind, name: &str) -> Occurrences {
        let callables = self.callables();
        let mut result = Occurrences::default();
        for definition in &callables.analysis.definitions {
            if definition.kind == kind && same_name(&definition.name, name) {
                result.declares = true;
                result.names.push(definition.range);
            }
        }
        for call in &callables.analysis.calls {
            if call.usage.kind == kind
                && same_name(&call.usage.name, name)
                && callables.source(call) != ModuleSource::BuiltIn
            {
                result.names.push(call.usage.range);
            }
        }
        if kind == CallableKind::Function {
            result.names.extend(
                self.root
                    .descendants_with_tokens()
                    .filter_map(NodeOrToken::into_token)
                    .filter(|token| {
                        matches!(
                            token.kind(),
                            TK_BLOCK_COMMENT | TK_DOUBLE_QUOTED_STRING | TK_SINGLE_QUOTED_STRING
                        )
                    })
                    .flat_map(|token| query::interpolated_function_names(&token))
                    .map(ByteRange::from)
                    .filter(|range| same_name(self.text(*range), name)),
            );
        }
        result
    }

    /// The names passed as text to the functions of Sass that look one up:
    /// `mixin-exists("name")`.
    fn looked_up(&self, target: &Target) -> Vec<ByteRange> {
        let functions: &[&str] = match target {
            Target::Global(_) => &["variable-exists", "global-variable-exists"],
            Target::Callable(CallableKind::Mixin, _) => &["mixin-exists", "get-mixin"],
            Target::Callable(CallableKind::Function, _) => &["function-exists", "get-function"],
            Target::Local(..) | Target::Parameter { .. } => return Vec::new(),
        };
        self.callables()
            .analysis
            .calls
            .iter()
            .filter(|call| functions.contains(&call.usage.name.as_str()))
            .filter_map(|call| call.arguments.first())
            .filter(|argument| {
                unquoted(self.text(argument.range))
                    .is_some_and(|name| same_name(name, target.name()))
            })
            .map(|argument| ByteRange::new(argument.range.start + 1, argument.range.end - 1))
            .collect()
    }

    /// Whether a call gets the word `name` as an argument, which may be how it
    /// learns the function to call: `map-loop($map, name)`.
    fn passes_by_name(&self, name: &str) -> bool {
        self.callables()
            .analysis
            .calls
            .iter()
            .filter(|call| !LOOKUPS.contains(&call.usage.name.as_str()))
            .flat_map(|call| &call.arguments)
            .map(|argument| self.text(argument.range))
            .any(|text| same_name(unquoted(text).unwrap_or(text), name))
    }

    /// Whether a `@forward` rule names or prefixes what it passes on.
    fn forwards_by_name(&self, name: &str) -> bool {
        let name = normalize_variable_name(name);
        self.root
            .descendants()
            .filter(|node| node.kind() == SCSS_AT_RULE)
            .map(|rule| normalize_variable_name(&rule.text().to_string()))
            .filter(|rule| rule.starts_with("@forward"))
            .any(|rule| {
                rule.split(|char: char| char.is_whitespace() || matches!(char, ',' | ';'))
                    .any(|word| word == name)
            })
    }

    /// The variable the parameter `name` of `definition` declares.
    fn parameter(&self, definition: &Callable, name: &str) -> Option<VariableTarget> {
        if !has_parameter(definition, name) {
            return None;
        }
        // The parameters are the first variables behind the name.
        self.variables()
            .resolution
            .variables
            .iter()
            .find(|variable| {
                variable.declares
                    && variable.occurrence.range.start >= definition.range.end
                    && same_name(&variable.occurrence.name, name)
            })
            .map(|variable| variable.target.clone())
    }

    fn meaning(&self) -> Meaning {
        let variables = self.variables().resolution.variables;
        let analysis = self.callables().analysis;
        let definitions = analysis.definitions.iter().map(|item| (item.kind, true));
        let calls = analysis.calls.iter().map(|call| (call.usage.kind, false));
        Meaning {
            variables: variables
                .into_iter()
                .map(|variable| (variable.target, variable.declares))
                .collect(),
            callables: definitions.chain(calls).collect(),
        }
    }
}

/// The functions of Sass that take the name of a variable, mixin or function.
const LOOKUPS: &[&str] = &[
    "variable-exists",
    "global-variable-exists",
    "mixin-exists",
    "get-mixin",
    "function-exists",
    "get-function",
];

/// The text between the quotes of a string.
fn unquoted(text: &str) -> Option<&str> {
    ['"', '\''].iter().find_map(|quote| {
        text.strip_prefix(*quote)
            .and_then(|text| text.strip_suffix(*quote))
    })
}

/// What each variable, mixin and function of a stylesheet refers to, in
/// source order, and whether it declares that. A rename must not change it.
#[derive(PartialEq, Eq)]
struct Meaning {
    variables: Vec<(VariableTarget, bool)>,
    callables: Vec<(CallableKind, bool)>,
}

fn has_parameter(definition: &Callable, name: &str) -> bool {
    definition
        .parameters
        .iter()
        .any(|parameter| same_name(&parameter.name, name))
}

/// The occurrences of one name in one stylesheet, without a `$`.
#[derive(Default)]
struct Occurrences {
    names: Vec<ByteRange>,
    declares: bool,
}

fn target_at(sheet: &Sheet<'_>, offset: u32) -> Option<Target> {
    let variables = sheet.variables();
    let callables = sheet.callables();
    if let Some(variable) = variables.variable_at(offset) {
        let name = variable.occurrence.name.clone();
        return match variables.source(&variable.target) {
            Some(ModuleSource::BuiltIn) => None,
            Some(_) => Some(Target::Global(name)),
            None => {
                let target = variable.target.clone();
                let definition = callables.analysis.definitions.iter().find(|definition| {
                    sheet.parameter(definition, &name).as_ref() == Some(&target)
                });
                Some(match definition {
                    Some(definition) => Target::Parameter {
                        kind: definition.kind,
                        callable: definition.name.clone(),
                        name,
                        local: Some(target),
                    },
                    None => Target::Local(name, target),
                })
            }
        };
    }
    if let Some(definition) = callables.definition_at(offset) {
        return Some(Target::Callable(definition.kind, definition.name.clone()));
    }
    if let Some(call) = callables.call_at(offset) {
        return (callables.source(call) != ModuleSource::BuiltIn)
            .then(|| Target::Callable(call.usage.kind, call.usage.name.clone()));
    }
    callables.analysis.calls.iter().find_map(|call| {
        let argument = call.arguments.iter().find_map(|argument| {
            let name = argument.name.as_ref()?;
            touches(argument_name(argument.range, name), offset).then_some(name)
        })?;
        (callables.source(call) != ModuleSource::BuiltIn).then(|| Target::Parameter {
            kind: call.usage.kind,
            callable: call.usage.name.clone(),
            name: argument.clone(),
            local: None,
        })
    })
}

/// The name of a named argument (`$name: value`) without its `$`.
fn argument_name(argument: ByteRange, name: &str) -> ByteRange {
    let start = argument.start + 1;
    ByteRange::new(start, start + name.len() as u32)
}

struct Rename<'a> {
    ctx: &'a Context,
    index: &'a Index,
    project_root: &'a str,
    server: Option<&'a WeakServer>,
    new_name: String,
    current: Sheet<'a>,
}

/// The names to replace in each stylesheet.
type Changes<'a> = Vec<(&'a Sheet<'a>, Vec<ByteRange>)>;

impl Rename<'_> {
    fn run(&self, target: &Target) -> ProviderResult<protocol::WorkspaceEdit> {
        match target {
            Target::Local(name, variable) => {
                let names = self.current.local_variable(variable);
                self.finish(target, name, vec![(&self.current, names)])
            }
            Target::Global(name) => {
                self.reject_theme_field(target, name)?;
                self.reject_theme_field(target, &self.new_name)?;
                self.shared(target, name, |sheet, name| sheet.global_variable(name))
            }
            Target::Callable(kind, name) => {
                if *kind == CallableKind::Function {
                    self.reject_native_function(target, name)?;
                }
                self.shared(target, name, |sheet, name| sheet.callable(*kind, name))
            }
            Target::Parameter {
                kind,
                callable,
                name,
                local,
            } => self.parameter(target, (*kind, callable), name, local.as_ref()),
        }
    }

    fn refuse<T>(&self, target: &Target, reason: impl std::fmt::Display) -> Result<T, BoxError> {
        Err(format!("cannot rename {}: {reason}", target.label(target.name())).into())
    }

    /// The path of a stylesheet as it is shown.
    fn relative(&self, path: &str) -> String {
        filepath::to_slash(&swlsp_ide::hover::rel_or(self.project_root, path))
    }

    /// Whether `path` belongs to an installed package.
    fn is_package(&self, path: &str) -> bool {
        self.relative(path)
            .split('/')
            .any(|part| matches!(part, "vendor" | "node_modules"))
    }

    /// A theme's field is also its key in the saved configuration and in
    /// snippets, and themes inherit it.
    fn reject_theme_field(&self, target: &Target, name: &str) -> Result<(), BoxError> {
        if self.current.uses_administration() {
            return Ok(());
        }
        let declarations = self.index.variable_declarations(name)?;
        let Some(field) = declarations
            .iter()
            .find(|declaration| declaration.kind == VariableOccurrenceKind::ThemeConfig)
        else {
            return Ok(());
        };
        self.refuse(
            target,
            format!(
                "${name} is a theme field in {}, and shops save their settings under its name",
                self.relative(&field.file)
            ),
        )
    }

    fn reject_native_function(&self, target: &Target, name: &str) -> Result<(), BoxError> {
        for name in [name, &self.new_name] {
            if is_native_function(name) {
                return self.refuse(
                    target,
                    format!("CSS or Sass has a function {name}() too, so its calls are ambiguous"),
                );
            }
        }
        Ok(())
    }

    /// Every stylesheet compiled with the current one that mentions one of `names`.
    fn sheets(&self, names: &[&str]) -> ProviderResult<Vec<Sheet<'_>>> {
        let names: Vec<String> = names
            .iter()
            .map(|name| normalize_variable_name(name))
            .collect();
        let mentions = |source: &str| {
            let source = source.replace('_', "-");
            names.iter().any(|name| source.contains(name.as_str()))
        };
        let mut open: BTreeMap<String, Arc<TextDocument>> = self
            .server
            .into_iter()
            .flat_map(WeakServer::open_documents)
            .filter_map(|document| {
                let path = swlsp_uriutil::path(&document.uri).ok()?;
                is_stylesheet(&path).then(|| (filepath::clean(&path), document))
            })
            .collect();
        open.insert(
            filepath::clean(&self.current.path),
            self.current.document.clone(),
        );
        let mut paths: BTreeSet<String> = self
            .index
            .stylesheets()?
            .iter()
            .map(|path| filepath::clean(path))
            .collect();
        paths.extend(open.keys().cloned());
        paths.retain(|path| is_stylesheet(path) && shares_style_area(path, &self.current.path));

        let mut result = Vec::new();
        for path in paths {
            if self.ctx.is_cancelled() {
                return Err("the rename was cancelled".into());
            }
            let document = match open.remove(&path) {
                Some(document) if mentions(document.source()) => document,
                Some(_) => continue,
                None => {
                    let source = match std::fs::read(&path) {
                        Ok(source) => String::from_utf8_lossy(&source).into_owned(),
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                        Err(error) => return Err(format!("read {path}: {error}").into()),
                    };
                    if !mentions(&source) {
                        continue;
                    }
                    let uri = swlsp_uriutil::file_uri(&path);
                    Arc::new(TextDocument::new(uri, &source, 0))
                }
            };
            result.extend(Sheet::new(self.index, path, document));
        }
        Ok(result)
    }

    /// Renames a name all stylesheets share.
    fn shared(
        &self,
        target: &Target,
        name: &str,
        occurrences: impl Fn(&Sheet<'_>, &str) -> Occurrences,
    ) -> ProviderResult<protocol::WorkspaceEdit> {
        let sheets = self.sheets(&[name, &self.new_name])?;
        // Another spelling of the same name (`a-b` and `a_b`) is no conflict.
        if !same_name(name, &self.new_name)
            && let Some(sheet) = sheets
                .iter()
                .find(|sheet| !occurrences(sheet, &self.new_name).names.is_empty())
        {
            return self.refuse(
                target,
                format!(
                    "{} already uses {}",
                    self.relative(&sheet.path),
                    target.label(&self.new_name)
                ),
            );
        }
        let mut changes = Changes::new();
        let mut declared = false;
        for sheet in &sheets {
            let found = occurrences(sheet, name);
            if matches!(target, Target::Callable(CallableKind::Function, _))
                && sheet.passes_by_name(name)
            {
                return self.refuse(
                    target,
                    format!(
                        "{} passes the word {name} to a call, which may call the function",
                        self.relative(&sheet.path)
                    ),
                );
            }
            if self.is_package(&sheet.path) {
                // An extension's Administration styles are compiled apart
                // from Shopware's and only import what those declare.
                if found.declares || (!found.names.is_empty() && !sheet.uses_administration()) {
                    return self.refuse_package(target, sheet, found.declares);
                }
                continue;
            }
            if matches!(target, Target::Callable(..)) && sheet.forwards_by_name(name) {
                return self.refuse(
                    target,
                    format!("a @forward in {} names it", self.relative(&sheet.path)),
                );
            }
            declared |= found.declares;
            let mut names = found.names;
            names.extend(sheet.looked_up(target));
            if !names.is_empty() {
                changes.push((sheet, names));
            }
        }
        if !declared {
            return self.refuse(target, "no stylesheet of the project declares it");
        }
        self.finish(target, name, changes)
    }

    fn refuse_package<T>(
        &self,
        target: &Target,
        sheet: &Sheet<'_>,
        declares: bool,
    ) -> Result<T, BoxError> {
        let verb = if declares { "declares" } else { "uses" };
        self.refuse(
            target,
            format!(
                "{}, which belongs to an installed package, {verb} it",
                self.relative(&sheet.path)
            ),
        )
    }

    /// Renames a parameter with the named arguments of every call.
    fn parameter(
        &self,
        target: &Target,
        (kind, callable): (CallableKind, &str),
        name: &str,
        local: Option<&VariableTarget>,
    ) -> ProviderResult<protocol::WorkspaceEdit> {
        let sheets = self.sheets(&[callable])?;
        let mut definitions: Vec<(&Sheet<'_>, Callable)> = Vec::new();
        let mut arguments = Changes::new();
        for sheet in &sheets {
            let callables = sheet.callables();
            definitions.extend(
                callables
                    .analysis
                    .definitions
                    .iter()
                    .filter(|item| item.kind == kind && same_name(&item.name, callable))
                    .map(|item| (sheet, item.clone())),
            );
            let names: Vec<ByteRange> = callables
                .analysis
                .calls
                .iter()
                .filter(|call| {
                    call.usage.kind == kind
                        && same_name(&call.usage.name, callable)
                        && callables.source(call) != ModuleSource::BuiltIn
                })
                .flat_map(|call| &call.arguments)
                .filter_map(|argument| {
                    let passed = argument.name.as_ref()?;
                    same_name(passed, name).then(|| argument_name(argument.range, passed))
                })
                .collect();
            if !names.is_empty() {
                arguments.push((sheet, names));
            }
        }
        let has_new_name = |definition: &Callable| {
            !same_name(name, &self.new_name) && has_parameter(definition, &self.new_name)
        };
        if arguments.is_empty()
            && let Some(local) = local
        {
            let own = definitions.iter().find(|(sheet, definition)| {
                is_same_file(&sheet.path, &self.current.path)
                    && sheet.parameter(definition, name).as_ref() == Some(local)
            });
            if own.is_some_and(|(_, definition)| has_new_name(definition)) {
                return self.refuse_parameter(target, kind, callable);
            }
            let names = self.current.local_variable(local);
            return self.finish(target, name, vec![(&self.current, names)]);
        }

        let label = callable_label(kind, callable);
        let [(sheet, definition)] = definitions.as_slice() else {
            let reason = if definitions.is_empty() {
                format!("no stylesheet of the project defines {label}")
            } else {
                let files: Vec<String> = definitions
                    .iter()
                    .map(|(sheet, _)| self.relative(&sheet.path))
                    .collect();
                format!(
                    "calls pass it by name, and {label} has several definitions ({})",
                    files.join(", ")
                )
            };
            return self.refuse(target, reason);
        };
        if self.is_package(&sheet.path) {
            return self.refuse_package(target, sheet, true);
        }
        if let Some((sheet, _)) = arguments
            .iter()
            .find(|(sheet, _)| self.is_package(&sheet.path))
        {
            return self.refuse_package(target, sheet, false);
        }
        if has_new_name(definition) {
            return self.refuse_parameter(target, kind, callable);
        }
        let Some(parameter) = sheet.parameter(definition, name) else {
            return self.refuse(target, format!("{label} has no such parameter"));
        };
        let names = sheet.local_variable(&parameter);
        match arguments
            .iter_mut()
            .find(|(other, _)| other.path == sheet.path)
        {
            Some((_, arguments)) => arguments.extend(names),
            None => arguments.push((sheet, names)),
        }
        self.finish(target, name, arguments)
    }

    fn refuse_parameter<T>(
        &self,
        target: &Target,
        kind: CallableKind,
        callable: &str,
    ) -> Result<T, BoxError> {
        self.refuse(
            target,
            format!(
                "{} already has a parameter ${}",
                callable_label(kind, callable),
                self.new_name
            ),
        )
    }

    /// The edits, once every changed stylesheet still means the same.
    fn finish(
        &self,
        target: &Target,
        name: &str,
        changes: Changes<'_>,
    ) -> ProviderResult<protocol::WorkspaceEdit> {
        let mut result = protocol::WorkspaceEdit::default();
        for (sheet, names) in changes {
            if self.is_package(&sheet.path) {
                return self.refuse_package(target, sheet, true);
            }
            let source = sheet.document.source();
            let mut builder = swlsp_rewrite::Builder::new(source);
            for range in names.into_iter().collect::<BTreeSet<_>>() {
                if !same_name(sheet.text(range), name) {
                    return self.refuse(
                        target,
                        format!("{} could not be read", self.relative(&sheet.path)),
                    );
                }
                builder.replace_range(range.into(), self.new_name.as_str())?;
            }
            let edits = builder.finish()?;
            let renamed = TextDocument::new(
                sheet.document.uri.clone(),
                &swlsp_rewrite::apply(source, &edits)?,
                0,
            );
            let renamed = Sheet::new(self.index, sheet.path.clone(), Arc::new(renamed));
            if renamed.is_none_or(|renamed| renamed.meaning() != sheet.meaning()) {
                return self.refuse(
                    target,
                    format!(
                        "{} would mean something else in {}",
                        target.label(&self.new_name),
                        self.relative(&sheet.path)
                    ),
                );
            }
            let lines = sheet.document.line_index();
            result.changes.insert(
                sheet.document.uri.clone(),
                edits
                    .into_iter()
                    .map(|edit| {
                        protocol::TextEdit::new(protocol_range(lines, edit.range), edit.new_text)
                    })
                    .collect(),
            );
        }
        Ok(result)
    }
}
