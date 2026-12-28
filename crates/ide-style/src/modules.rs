//! The Sass modules of an open document, and the places of what it and the
//! workspace declare. Shared by the mixin and variable lookups.

use swlsp_lsp_protocol as protocol;
use swlsp_style::{ByteRange, SourcePosition, module_namespaces};
use swlsp_syntax::{LineIndex, SyntaxNode};
use swlsp_uriutil::filepath;

/// Which stylesheet a mixin or variable is taken from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ModuleSource {
    /// No namespace: any imported stylesheet.
    Global,
    /// The module behind a `@use` namespace.
    Module(String),
    /// A namespace no `@use` of the document declares.
    UnknownModule,
    /// A module of Sass itself (`meta.load-css`).
    BuiltIn,
}

/// The `@use` rules of a document.
pub(crate) struct Modules(Vec<(Option<String>, String)>);

impl Modules {
    pub fn of(root: &SyntaxNode) -> Self {
        Self(module_namespaces(root))
    }

    pub fn source(&self, namespace: Option<&str>) -> ModuleSource {
        let Some(namespace) = namespace else {
            return ModuleSource::Global;
        };
        match self
            .0
            .iter()
            .find(|(name, _)| name.as_deref() == Some(namespace))
        {
            Some((_, url)) if url.starts_with("sass:") => ModuleSource::BuiltIn,
            Some((_, url)) => ModuleSource::Module(url.clone()),
            None => ModuleSource::UnknownModule,
        }
    }

    /// Whether a module is used `as *`.
    pub fn has_global(&self) -> bool {
        self.0.iter().any(|(namespace, _)| namespace.is_none())
    }
}

/// Whether the indexed `file` is the open document at `path`, whose live tree
/// wins over its index entry. An indexed path may use other separators on
/// Windows.
pub(crate) fn is_same_file(file: &str, path: &str) -> bool {
    file == path || filepath::clean(file) == filepath::clean(path)
}

/// Whether `offset` is on `range` or directly behind it, where an editor
/// puts the cursor after a name.
pub(crate) fn touches(range: ByteRange, offset: u32) -> bool {
    offset >= range.start && offset <= range.end
}

/// Whether `path` belongs to an installed package of the project.
pub(crate) fn is_package(project_root: &str, path: &str) -> bool {
    filepath::to_slash(&swlsp_ide::hover::rel_or(project_root, path))
        .split('/')
        .any(|part| matches!(part, "vendor" | "node_modules"))
}

/// The name of a named argument (`$name: value`) without its `$`.
pub(crate) fn argument_name(argument: ByteRange, name: &str) -> ByteRange {
    let start = argument.start + 1;
    ByteRange::new(start, start + name.len() as u32)
}

/// The location of an occurrence, computed from the live lines when it is in
/// the open document.
pub(crate) fn location(
    file: &str,
    range: ByteRange,
    (start, end): (SourcePosition, SourcePosition),
    current_path: &str,
    current_lines: &LineIndex,
) -> protocol::Location {
    let position = |position: SourcePosition| protocol::Position {
        line: position.line,
        character: position.character,
    };
    protocol::Location {
        uri: swlsp_uriutil::file_uri(file),
        range: if file == current_path {
            swlsp_lsp::protocol_range(current_lines, range.into())
        } else {
            protocol::Range {
                start: position(start),
                end: position(end),
            }
        },
    }
}
