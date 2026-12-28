//! Moves an SCSS variable with its value from a theme's stylesheet to its
//! `theme.json`, where a shop can change it.

use std::sync::Arc;

use swlsp_ide::codeaction::{line_start_offset, text_edit, token_start, trimmed_end};
use swlsp_lsp::{
    ActionProvider, CodeActionRequest, Context, DocumentResolver, TextDocument, protocol_range,
};
use swlsp_lsp_protocol::{self as protocol, CodeActionKind};
use swlsp_parser_scss::query;
use swlsp_parser_scss::syntax::{SCSS_STYLESHEET, SCSS_VARIABLE_DECLARATION};
use swlsp_style::{Index, VariableOccurrence};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, SyntaxToken, TextSize};
use swlsp_theme::NewThemeField;
use swlsp_uriutil::filepath;

use crate::imports::resources_directory;
use crate::theme_field::{field_plan, field_value, theme_of};
use crate::variables::DocumentVariables;

pub struct ThemeFieldActionProvider {
    index: Option<Arc<Index>>,
    /// Reads the `theme.json` as the editor has it.
    documents: Arc<dyn DocumentResolver>,
}

impl ThemeFieldActionProvider {
    pub fn new(index: Option<Arc<Index>>, documents: Arc<dyn DocumentResolver>) -> Self {
        Self { index, documents }
    }

    fn action(&self, ctx: &Context, request: &CodeActionRequest) -> Option<protocol::CodeAction> {
        let document = request.document.as_ref()?;
        let theme = theme_of(document)?;
        let root = document.root()?;
        let start = request.params.range.start;
        let offset = document
            .line_index()
            .offset_utf16(start.line, start.character);
        let (declaration, variable) = declaration_at(&root, offset)?;
        let name = variable.text().trim_start_matches('$');
        let (kind, value) = field_value(&declaration, name)?;
        if !self.is_only_declaration(document, &root, name)? {
            return None;
        }
        let field = NewThemeField {
            key: name.to_owned(),
            kind,
            value,
        };
        let plan = field_plan(ctx, self.documents.as_ref(), &theme, &field).ok()??;
        let lines = plan.line_index.as_ref()?;
        let added = plan
            .edits
            .iter()
            .map(|edit| {
                protocol::TextEdit::new(protocol_range(lines, edit.range), edit.new_text.clone())
            })
            .collect();
        let (start, end) = removal(document.source(), &declaration, &variable);
        Some(protocol::CodeAction {
            title: format!("Shopware: Move ${name} to theme.json"),
            kind: Some(CodeActionKind::REFACTOR_REWRITE),
            edit: Some(protocol::WorkspaceEdit {
                changes: [
                    (plan.uri.clone(), added),
                    (
                        document.uri.clone(),
                        vec![text_edit(request, start, end, "")],
                    ),
                ]
                .into(),
                ..protocol::WorkspaceEdit::default()
            }),
            ..protocol::CodeAction::default()
        })
    }

    /// Whether the styles mean the same with the one declaration of `name` in
    /// `document` in front of all of them.
    fn is_only_declaration(
        &self,
        document: &TextDocument,
        root: &SyntaxNode,
        name: &str,
    ) -> Option<bool> {
        let path = filepath::clean(&swlsp_uriutil::path(&document.uri).ok()?);
        let resources = format!("{}/", filepath::to_slash(&resources_directory(&path)?));
        let index = self.index.as_deref()?;
        let declarations = DocumentVariables::new(index, &path, root)
            .declarations(name)
            .ok()?;
        // This one, which comes first as part of the open document.
        let mut others = declarations.iter().skip(1);
        // A theme's `overrides.scss` is compiled in front of Bootstrap and
        // the Storefront already. Elsewhere the variable has another value in
        // their styles than behind the declaration.
        let is_first = filepath::base(&path) == "overrides.scss";
        Some(!others.any(|other: &VariableOccurrence| {
            let file = filepath::to_slash(&filepath::clean(&other.file));
            file.starts_with(&resources) || (!is_first && is_storefront(&file))
        }))
    }
}

impl ActionProvider for ThemeFieldActionProvider {
    fn code_action_kinds(&self) -> Vec<CodeActionKind> {
        vec![CodeActionKind::REFACTOR_REWRITE]
    }

    fn get_code_actions(
        &self,
        ctx: &Context,
        request: &CodeActionRequest,
    ) -> Vec<protocol::CodeAction> {
        self.action(ctx, request).into_iter().collect()
    }
}

/// The complete top-level declaration of a variable around `offset`, with the
/// variable.
fn declaration_at(root: &SyntaxNode, offset: u32) -> Option<(SyntaxNode, SyntaxToken)> {
    let offset = TextSize::from(offset);
    let declaration = root
        .token_at_offset(offset)
        .filter_map(|token| {
            token
                .parent_ancestors()
                .find(|node| node.kind() == SCSS_VARIABLE_DECLARATION)
        })
        .find(|declaration| {
            declaration
                .parent()
                .is_some_and(|parent| parent.kind() == SCSS_STYLESHEET)
        })?;
    let variable = declaration
        .children()
        .find_map(|child| query::variable_token(&child))?;
    let range = declaration.range_trimmed_trivia();
    (variable.text_range().start() <= offset
        && offset <= range.end()
        && declaration.text().to_string().ends_with(';'))
    .then_some((declaration, variable))
}

/// The range that removes `declaration`: its whole lines when it has them for
/// itself. A comment beside it stays.
fn removal(source: &str, declaration: &SyntaxNode, variable: &SyntaxToken) -> (u32, u32) {
    let (start, end) = (token_start(variable), trimmed_end(declaration));
    let line_start = line_start_offset(source.as_bytes(), start);
    let rest = &source[end as usize..];
    let line_rest = rest.split_inclusive('\n').next().unwrap_or_default();
    if source[line_start as usize..start as usize]
        .trim()
        .is_empty()
        && line_rest.trim().is_empty()
    {
        (line_start, end + line_rest.len() as u32)
    } else {
        (start, end)
    }
}

/// Whether `file` belongs to Shopware's Storefront or its libraries.
fn is_storefront(file: &str) -> bool {
    [
        "/src/Storefront/Resources/",
        "/vendor/shopware/",
        "/app/storefront/vendor/",
    ]
    .iter()
    .any(|directory| file.contains(directory))
}

#[cfg(test)]
#[path = "tests/theme_field.rs"]
mod tests;
