//! Mixin and function lookup shared by the SCSS providers and inspections:
//! the indexed definitions and calls, with those of the open document taken from its
//! live tree.

use swlsp_store::Result;
use swlsp_style::{
    Call, CallUsage, Callable, CallableAnalysis, CallableKind, Index, analyze_callables,
    is_module_file, normalize_variable_name, shares_style_area,
};
use swlsp_syntax::SyntaxNode;

use crate::modules::{ModuleSource, Modules, is_same_file, touches};

/// The mixins and functions of one open document and the workspace behind it.
pub(crate) struct DocumentCallables<'a> {
    index: &'a Index,
    path: &'a str,
    pub analysis: CallableAnalysis,
    modules: Modules,
}

impl<'a> DocumentCallables<'a> {
    pub fn new(index: &'a Index, path: &'a str, root: &SyntaxNode) -> Self {
        Self {
            index,
            path,
            analysis: analyze_callables(path, root),
            modules: Modules::of(root),
        }
    }

    fn is_open(&self, file: &str) -> bool {
        is_same_file(file, self.path)
    }

    pub fn call_at(&self, offset: u32) -> Option<&Call> {
        self.analysis
            .calls
            .iter()
            .find(|call| touches(call.usage.range, offset))
    }

    pub fn definition_at(&self, offset: u32) -> Option<&Callable> {
        self.analysis
            .definitions
            .iter()
            .find(|definition| touches(definition.range, offset))
    }

    /// Whether the open document itself defines the mixin or function `name`.
    pub fn defines(&self, kind: CallableKind, name: &str) -> bool {
        let normalized = normalize_variable_name(name);
        self.analysis.definitions.iter().any(|definition| {
            definition.kind == kind && normalize_variable_name(&definition.name) == normalized
        })
    }

    pub fn source(&self, call: &Call) -> ModuleSource {
        self.modules.source(call.namespace.as_deref())
    }

    /// Whether `@use … as *` puts the members of a module, which may rename
    /// what it forwards, into the global scope.
    pub fn uses_global_module(&self) -> bool {
        self.modules.has_global()
    }

    /// Every definition of the mixin or function `name` in the workspace.
    pub fn definitions(&self, kind: CallableKind, name: &str) -> Result<Vec<Callable>> {
        let normalized = normalize_variable_name(name);
        let mut result: Vec<Callable> = self
            .analysis
            .definitions
            .iter()
            .filter(|definition| {
                definition.kind == kind && normalize_variable_name(&definition.name) == normalized
            })
            .cloned()
            .collect();
        result.extend(
            self.index
                .callable_definitions(kind, name)?
                .into_iter()
                .filter(|definition| !self.is_open(&definition.file)),
        );
        Ok(result)
    }

    /// The mixins or functions a call can name behind `namespace`, those of
    /// the open document first.
    pub fn available(&self, kind: CallableKind, namespace: Option<&str>) -> Result<Vec<Callable>> {
        let source = self.modules.source(namespace);
        if matches!(source, ModuleSource::UnknownModule | ModuleSource::BuiltIn) {
            return Ok(Vec::new());
        }
        let mut result: Vec<Callable> = self
            .analysis
            .definitions
            .iter()
            .filter(|definition| definition.kind == kind)
            .cloned()
            .collect();
        result.extend(
            self.index
                .all_callable_definitions(kind)?
                .into_iter()
                .filter(|definition| {
                    !self.is_open(&definition.file)
                        && shares_style_area(&definition.file, self.path)
                }),
        );
        if let ModuleSource::Module(url) = &source
            && result
                .iter()
                .any(|definition| is_module_file(&definition.file, url))
        {
            // Otherwise the module only forwards those of other files.
            result.retain(|definition| is_module_file(&definition.file, url));
        }
        Ok(result)
    }

    /// The calls of the mixin or function `name` in stylesheets compiled with this one.
    pub fn usages(&self, kind: CallableKind, name: &str) -> Result<Vec<CallUsage>> {
        let normalized = normalize_variable_name(name);
        let mut result: Vec<CallUsage> = self
            .analysis
            .calls
            .iter()
            .filter(|call| {
                call.usage.kind == kind
                    && normalize_variable_name(&call.usage.name) == normalized
                    && self.source(call) != ModuleSource::BuiltIn
            })
            .map(|call| call.usage.clone())
            .collect();
        result.extend(
            self.index
                .callable_usages(kind, name)?
                .into_iter()
                .filter(|usage| {
                    !self.is_open(&usage.file) && shares_style_area(&usage.file, self.path)
                }),
        );
        Ok(result)
    }

    /// The definitions `call` can resolve to.
    pub fn candidates(&self, call: &Call, definitions: &[Callable]) -> Vec<Callable> {
        let source = self.source(call);
        definitions
            .iter()
            .filter(|definition| shares_style_area(&definition.file, self.path))
            .filter(|definition| match &source {
                ModuleSource::Global => true,
                ModuleSource::Module(url) => is_module_file(&definition.file, url),
                ModuleSource::UnknownModule | ModuleSource::BuiltIn => false,
            })
            .cloned()
            .collect()
    }

    /// The definitions to show for `call`: those it can resolve to, or else
    /// every one its module may forward.
    pub fn targets(&self, call: &Call) -> Result<Vec<Callable>> {
        if self.source(call) == ModuleSource::BuiltIn {
            return Ok(Vec::new());
        }
        let mut definitions = self.definitions(call.usage.kind, &call.usage.name)?;
        let candidates = self.candidates(call, &definitions);
        if !candidates.is_empty() {
            return Ok(candidates);
        }
        definitions.retain(|definition| shares_style_area(&definition.file, self.path));
        Ok(definitions)
    }
}

/// The parameters of `definition` as written: `$color`, `$size: 1rem`,
/// `$rest...`.
pub(crate) fn parameter_labels(definition: &Callable) -> Vec<String> {
    definition
        .parameters
        .iter()
        .map(|parameter| {
            let name = &parameter.name;
            match (parameter.rest, parameter.has_default) {
                (true, _) => format!("${name}..."),
                (false, true) => format!("${name}: {}", parameter.default),
                (false, false) => format!("${name}"),
            }
        })
        .collect()
}

/// The comment with its line breaks and indentation, which Markdown would
/// drop, and without markup other than inline code.
pub(crate) fn comment_markdown(comment: &str) -> String {
    let mut result = String::new();
    for (index, line) in comment.lines().enumerate() {
        if index > 0 {
            result.push_str("  \n");
        }
        let text = line.trim_start_matches(' ');
        result.extend(std::iter::repeat_n('\u{a0}', line.len() - text.len()));
        if text.is_empty() {
            result.push('\u{a0}');
        }
        let mut in_code = false;
        for (position, char) in text.char_indices() {
            if char == '`' {
                // An unpaired one opens no code.
                in_code = !in_code && text[position + 1..].contains('`');
            } else if !in_code
                && (matches!(char, '<' | '*' | '_' | '[' | '\\' | '~')
                    || (position == 0 && matches!(char, '#' | '>' | '-' | '+' | '=')))
            {
                result.push('\\');
            }
            result.push(char);
        }
    }
    result
}
