//! The component loading inspection and its fix: the component's file
//! exports the configuration, and the file that imported it registers the
//! component with a dynamic import.

use std::sync::Arc;

use swlsp_lsp::{
    BoxError, Context, DocumentSnapshot, FixContext, FixId, FixPresentation, FixResolution,
    Inspection, QuickFix, RewriteQuickFix, bind_fix,
};
use swlsp_lsp_protocol as protocol;
use swlsp_parser_js::query as jsquery;
use swlsp_parser_js::syntax::{
    JS_EXPRESSION_STATEMENT, JS_FUNCTION, JS_IDENTIFIER, JS_IMPORT_STATEMENT, JS_OBJECT, JS_STRING,
    JS_TYPE_DECLARATION, JS_VARIABLE_DECLARATION, TK_IDENTIFIER, TK_OPEN_BRACE, TK_OPERATOR,
};
use swlsp_rewrite::{Builder, DocumentPlan, HandleError, WorkspacePlan, removal_range};
use swlsp_shopware::SupportedVersions;
use swlsp_syntax::{SyntaxElement, SyntaxNode, SyntaxNodeExt, TextRange};
use swlsp_uriutil::filepath;

use crate::diagnostics::{
    AdminComponentLoadingAnalyzer, DeclaredAnalyzer, SyncRegistration, count_mentions,
};
use crate::inspections::{BoundInspection, resolve_anchor};

pub(super) const LOAD_ADMIN_COMPONENT_LAZILY_FIX_ID: &str = "load-admin-component-lazily";

const STYLE_EXTENSIONS: &[&str] = &[".scss", ".sass", ".css", ".less"];

pub fn new_admin_component_loading(versions: impl Into<SupportedVersions>) -> Arc<dyn Inspection> {
    let mut definition = AdminComponentLoadingAnalyzer::INSPECTION.definition();
    for problem in &mut definition.problems {
        // The component works; it only loads earlier than it has to.
        problem.default_severity = protocol::DiagnosticSeverity::INFORMATION;
    }
    Arc::new(BoundInspection {
        definition,
        analyzers: vec![Arc::new(AdminComponentLoadingAnalyzer::new(versions))],
        fixes: vec![Arc::new(LoadComponentLazilyFix)],
        bind: Some(Arc::new(|_, _| {
            vec![bind_fix(LOAD_ADMIN_COMPONENT_LAZILY_FIX_ID, ())]
        })),
    })
}

struct LoadComponentLazilyFix;

impl QuickFix for LoadComponentLazilyFix {
    fn id(&self) -> FixId {
        FixId::from(LOAD_ADMIN_COMPONENT_LAZILY_FIX_ID)
    }

    fn present(
        &self,
        ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        // Whether the fix applies depends on the file that imports this one.
        if self.build(ctx, fix).is_err() {
            return Ok(None);
        }
        Ok(Some(FixPresentation {
            title: "Register the component with a dynamic import".to_owned(),
            kind: Some(protocol::CodeActionKind::QUICKFIX),
            // Another file may rely on this one running on boot: a person
            // decides, `check --fix` does not.
            preferred: false,
            resolution: FixResolution::Lazy,
        }))
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for LoadComponentLazilyFix {
    // Two components usually share the file that imports them.
    fn supports_fix_all(&self) -> bool {
        false
    }

    fn build(&self, ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        let stale = || -> BoxError { Box::new(HandleError::Stale) };
        let document = &fix.document;
        let root = document.root().ok_or_else(stale)?;
        let SyntaxElement::Node(name) = resolve_anchor(fix)? else {
            return Err(stale());
        };
        let call = jsquery::call_at(&name).ok_or_else(stale)?;
        let registration = SyncRegistration::from_call(&root, &call).ok_or_else(stale)?;
        let statement = call
            .parent()
            .filter(|parent| parent.kind() == JS_EXPRESSION_STATEMENT)
            .filter(|parent| parent.parent().as_ref() == Some(&root))
            .ok_or("the component is not registered at the top level of its file")?;
        if !holds_only(&root, &statement) {
            return Err("the file does more than register the component".into());
        }
        let mut arguments = vec![source_of(&registration.name)];
        if registration.method == "extend" {
            let parent = jsquery::string_argument(&call, 1)
                .ok_or("the parent component is not a string literal")?;
            arguments.push(source_of(&parent));
        }

        let path = filepath::clean(&swlsp_uriutil::path(&document.uri)?);
        let (importer, import) = find_importer(ctx, fix, &path)?;
        let specifier = import
            .children()
            .find(|child| child.kind() == JS_STRING)
            .ok_or_else(stale)?;
        arguments.push(format!("() => import({})", source_of(&specifier)));
        let lazy = format!(
            "Shopware.Component.{}({});",
            registration.method,
            arguments.join(", ")
        );

        let mut component = Builder::new(document.source());
        let whole = statement.range_trimmed_trivia();
        let configuration = registration.argument.range_trimmed_trivia();
        component.replace_range(
            TextRange::new(whole.start(), configuration.start()),
            "export default ",
        )?;
        component.replace_range(TextRange::new(configuration.end(), whole.end()), ";")?;
        if let Some(range) = unused_component_binding(document.source(), &root)? {
            component.replace_range(range, "")?;
        }

        let target = &importer.document;
        Ok(WorkspacePlan {
            documents: vec![
                DocumentPlan::new(
                    document.uri.clone(),
                    Some(document.version),
                    document.source_arc().clone(),
                    component.finish()?,
                )
                .with_line_index(document.line_index_arc().clone()),
                DocumentPlan::new(
                    target.uri.clone(),
                    importer.version,
                    target.source_arc().clone(),
                    register_lazily(target.source(), &import, &lazy)?.finish()?,
                )
                .with_line_index(target.line_index_arc().clone()),
            ],
            ..WorkspacePlan::default()
        })
    }
}

fn source_of(node: &SyntaxNode) -> String {
    node.text().to_string().trim().to_owned()
}

/// Whether nothing but `registration` has an effect when the file runs: a
/// module, a mixin or another component registered in it, or by a file it
/// imports for its effects, would be missing until the component loads.
fn holds_only(root: &SyntaxNode, registration: &SyntaxNode) -> bool {
    root.children().all(|node| match node.kind() {
        JS_IMPORT_STATEMENT => side_effect_import(&node)
            .is_none_or(|path| STYLE_EXTENSIONS.contains(&filepath::ext(&path))),
        JS_VARIABLE_DECLARATION | JS_TYPE_DECLARATION => true,
        _ => {
            // `function name() { … }`; one called on the spot is a call.
            node == *registration
                || node
                    .first_child()
                    .is_some_and(|child| child.kind() == JS_FUNCTION)
        }
    })
}

/// The path of an `import './file'` without bindings.
fn side_effect_import(import: &SyntaxNode) -> Option<String> {
    let binds = import
        .children_with_tokens()
        .filter_map(|element| element.into_token())
        .any(|token| [TK_IDENTIFIER, TK_OPEN_BRACE, TK_OPERATOR].contains(&token.kind()));
    if binds {
        return None;
    }
    let source = import.children().find(|child| child.kind() == JS_STRING)?;
    Some(jsquery::string_value(&source))
}

/// The one `import './component'` of `path` in the directories above it, up
/// to the Administration's `src`. An extension's entry point and the
/// `index.js` of its modules import components that way.
fn find_importer(
    ctx: &Context,
    fix: &FixContext,
    path: &str,
) -> Result<(DocumentSnapshot, SyntaxNode), BoxError> {
    let mut found = None;
    let mut directory = filepath::dir(path);
    while filepath::to_slash(&directory).contains("/app/administration/") {
        ctx.check()?;
        for file in scripts_in(&directory) {
            if file == path {
                continue;
            }
            let uri = swlsp_uriutil::file_uri(&file);
            let Ok(snapshot) = fix.documents.resolve_document(ctx, &uri) else {
                continue;
            };
            let Some(root) = snapshot.document.root() else {
                continue;
            };
            for import in root
                .children()
                .filter(|node| node.kind() == JS_IMPORT_STATEMENT)
            {
                if !side_effect_import(&import)
                    .is_some_and(|target| imports_file(&directory, &target, path))
                {
                    continue;
                }
                if found.is_some() {
                    return Err("several files import the component".into());
                }
                found = Some((snapshot.clone(), import));
            }
        }
        directory = filepath::dir(&directory);
    }
    found.ok_or_else(|| "no file above the component imports it".into())
}

/// The scripts directly in `directory`, sorted.
fn scripts_in(directory: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut files: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| {
            matches!(filepath::ext(name), ".js" | ".ts")
                && !name.ends_with(".d.ts")
                && !name.contains(".spec.")
        })
        .map(|name| filepath::join(&[directory, name.as_str()]))
        .collect();
    files.sort();
    files
}

/// Whether `import '<target>'` in `directory` loads the script `path`.
fn imports_file(directory: &str, target: &str, path: &str) -> bool {
    if !target.starts_with('.') {
        return false;
    }
    let base = filepath::join(&[directory, target]);
    ["", ".js", ".ts", "/index.js", "/index.ts"]
        .iter()
        .any(|suffix| filepath::clean(&format!("{base}{suffix}")) == path)
}

/// Replaces `import` with the registration `lazy`, kept below the imports.
fn register_lazily(source: &str, import: &SyntaxNode, lazy: &str) -> Result<Builder, BoxError> {
    let range = import.range_trimmed_trivia();
    let mut builder = Builder::new(source);
    let last = import
        .siblings(swlsp_syntax::rowan::Direction::Next)
        .skip(1)
        .filter(|node| node.kind() == JS_IMPORT_STATEMENT)
        .last();
    let Some(last) = last else {
        let after_import = import
            .prev_sibling()
            .is_some_and(|node| node.kind() == JS_IMPORT_STATEMENT);
        let gap = if after_import { "\n" } else { "" };
        builder.replace_range(range, format!("{gap}{lazy}"))?;
        return Ok(builder);
    };
    // One block of registrations, set off from the imports.
    let follows_registration = last.next_sibling().is_some_and(|next| {
        next.kind() == JS_EXPRESSION_STATEMENT
            && next
                .first_child()
                .and_then(|call| jsquery::call_name(&call))
                .is_some_and(|name| name.starts_with("Shopware.Component."))
    });
    let end = last.range_trimmed_trivia().end().into();
    builder.replace_range(removal_range(source, range)?, "")?;
    if follows_registration {
        let next = last.next_sibling().ok_or(HandleError::Stale)?;
        builder.insert(
            next.range_trimmed_trivia().start().into(),
            format!("{lazy}\n"),
        )?;
    } else {
        builder.insert(end, format!("\n\n{lazy}"))?;
    }
    Ok(builder)
}

/// What to delete of `const { Component } = Shopware` when only the
/// registration used it.
fn unused_component_binding(
    source: &str,
    root: &SyntaxNode,
) -> Result<Option<TextRange>, BoxError> {
    if count_mentions(root, "Component") != 2 {
        return Ok(None);
    }
    for declaration in root
        .children()
        .filter(|node| node.kind() == JS_VARIABLE_DECLARATION)
    {
        let mut children = declaration.children();
        let (Some(pattern), Some(value)) = (children.next(), children.next()) else {
            continue;
        };
        if pattern.kind() != JS_OBJECT
            || value.kind() != JS_IDENTIFIER
            || source_of(&value) != "Shopware"
        {
            continue;
        }
        let bindings: Vec<SyntaxNode> = pattern.children().collect();
        let Some(index) = bindings
            .iter()
            .position(|binding| source_of(binding) == "Component")
        else {
            continue;
        };
        let range = |index: usize| bindings[index].range_trimmed_trivia();
        return Ok(Some(if bindings.len() == 1 {
            removal_range(source, declaration.range_trimmed_trivia())?
        } else if index + 1 < bindings.len() {
            TextRange::new(range(index).start(), range(index + 1).start())
        } else {
            TextRange::new(range(index - 1).end(), range(index).end())
        }));
    }
    Ok(None)
}
