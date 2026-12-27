//! Render byte-oriented Twig origins as short, clickable Markdown rows.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;
use swlsp_lsp::{Context, HoverRequest, WeakServer};
use swlsp_php::PhpIndex;
use swlsp_php_types::Type;
use swlsp_syntax::{LineIndex, SyntaxNodeExt as _};
use swlsp_twig::{OriginKind, OriginTrace, VariableOrigin};
use swlsp_uriutil::{file_uri, filepath};

pub(super) fn append_origins(
    markdown: &mut String,
    mut trace: OriginTrace,
    request: &HoverRequest,
    ctx: &Context,
    server: Option<&WeakServer>,
    php: Option<&PhpIndex>,
) {
    if trace.steps.is_empty() || ctx.is_cancelled() {
        return;
    }
    let mut indexes = HashMap::new();
    if let (Some(server), Some(php)) = (server, php) {
        live_php_ranges(&mut trace, &mut indexes, server, php, ctx);
        if trace.steps.is_empty() || ctx.is_cancelled() {
            return;
        }
    }
    if trace.alternatives_from != Some(0) {
        markdown.push_str("\n\n**Origin**\n");
    }
    for (index, step) in trace.steps.iter().enumerate() {
        if ctx.is_cancelled() {
            return;
        }
        if trace.alternatives_from == Some(index) {
            markdown.push_str("\n\n**Possible callers**\n");
        }
        let label = match &step.kind {
            OriginKind::Member { .. } => "",
            OriginKind::Slot { .. } => "registered slot default ",
            OriginKind::Loop => "for ",
            OriginKind::LoopKey => "for key ",
            OriginKind::Assignment => "set ",
            OriginKind::With => "with ",
            OriginKind::Annotation => "@var ",
            OriginKind::Types => "types ",
            OriginKind::Caller(_) if trace.alternatives_from.is_none_or(|start| index < start) => {
                "possible "
            }
            OriginKind::Caller(_) => "",
            OriginKind::Render(_) => "render ",
            OriginKind::Global => "global ",
        };
        let _ = write!(markdown, "\n- {label}");
        if let OriginKind::Caller(kind) = &step.kind {
            let _ = write!(markdown, "{} ", kind.as_str());
        }
        markdown.push_str(&inline_code(&step.expression));
        let position = source_position(step, request, &mut indexes);
        let link_text = match &step.kind {
            OriginKind::Member { label: symbol, .. } => {
                markdown.push_str(" →");
                inline_code(short_name(symbol))
            }
            _ => position.map_or_else(String::new, |(line, _)| {
                inline_code(&format!("{}:{line}", filepath::base_name(&step.path)))
            }),
        };
        if let Some((line, column)) = position {
            let uri = file_uri(&step.path);
            let _ = write!(markdown, " [{link_text}]({uri}#L{line},{column})");
        } else if !link_text.is_empty() {
            let _ = write!(markdown, " {link_text}");
        }
        if let Some(ty) = short_type(&step.ty) {
            let _ = write!(markdown, " · {}", inline_code(&ty));
        }
    }
    if trace.truncated {
        markdown.push_str("\n- …");
    }
}

/// `file:line`, linked to the exact position when the source is readable.
pub(super) fn source_link(
    path: &str,
    range: swlsp_syntax::TextRange,
    live_source: Option<Arc<str>>,
) -> String {
    let name = filepath::base_name(path);
    let source = live_source.or_else(|| std::fs::read_to_string(path).ok().map(Into::into));
    match source.map(LineIndex::new) {
        Some(index) if usize::from(range.end()) <= index.source().len() => {
            let (line, column) = index.position_utf16(range.start().into());
            let (line, column) = (line + 1, column + 1);
            let label = inline_code(&format!("{name}:{line}"));
            format!("[{label}]({}#L{line},{column})", file_uri(path))
        }
        _ => inline_code(name),
    }
}

type Indexes = HashMap<String, Option<Arc<LineIndex>>>;

/// Rebind only the indexed targets in open PHP documents. Their old byte
/// offsets are unsafe even when the edit just inserted a blank line.
fn live_php_ranges(
    trace: &mut OriginTrace,
    indexes: &mut Indexes,
    server: &WeakServer,
    php: &PhpIndex,
    ctx: &Context,
) {
    for doc in server.open_documents() {
        if ctx.is_cancelled() {
            return;
        }
        if doc.language != Some(swlsp_language::LanguageId::Php) {
            continue;
        }
        let Ok(path) = swlsp_uriutil::path(&doc.uri) else {
            continue;
        };
        if !trace
            .steps
            .iter()
            .any(|step| swlsp_twig::same_path(&step.path, &path))
        {
            continue;
        }
        let state = swlsp_lsp_phpanalysis::for_document(php, &doc)
            .ok()
            .flatten();
        let contexts = std::cell::OnceCell::new();
        let globals = std::cell::OnceCell::new();
        let mut kept = 0;
        trace.steps.retain_mut(|step| {
            if !swlsp_twig::same_path(&step.path, &path) {
                kept += 1;
                return true;
            }
            let range = state.as_ref().and_then(|state| match &step.kind {
                OriginKind::Member { id, .. } => state
                    .document
                    .symbols
                    .iter()
                    .find(|symbol| symbol.id == *id)
                    .map(swlsp_ide_php_support::reference::symbol_range),
                OriginKind::Render(template) => {
                    let root = doc.root()?;
                    let contexts = contexts.get_or_init(|| {
                        swlsp_php::extract_twig_template_contexts(
                            &path,
                            &root,
                            doc.source(),
                            &state.document,
                        )
                    });
                    let variable = contexts
                        .iter()
                        .find(|c| c.template == *template)?
                        .variables
                        .iter()
                        .find(|variable| variable.name == step.expression)?;
                    Some(swlsp_syntax::TextRange::new(
                        variable.range.start.into(),
                        variable.range.end.into(),
                    ))
                }
                OriginKind::Global => {
                    let root = doc.root()?;
                    let globals = globals.get_or_init(|| {
                        swlsp_twig::globals_in_php_extension(&path, &root, Some(&state.document))
                    });
                    globals
                        .iter()
                        .find(|global| global.name == step.expression)
                        .map(|global| global.range)
                }
                _ => None,
            });
            let Some(range) = range else {
                if let Some(start) = &mut trace.alternatives_from
                    && kept < *start
                {
                    *start -= 1;
                }
                return false;
            };
            step.range = range;
            indexes.insert(step.path.clone(), Some(doc.line_index_arc().clone()));
            kept += 1;
            true
        });
    }
    if trace
        .alternatives_from
        .is_some_and(|start| start + 1 >= trace.steps.len())
    {
        trace.alternatives_from = None;
    }
}

fn source_position(
    step: &VariableOrigin,
    request: &HoverRequest,
    indexes: &mut Indexes,
) -> Option<(u32, u32)> {
    if step.path.is_empty() || step.range.is_empty() {
        return None;
    }
    let index = if step.root.is_some() && step.root == request.root {
        request.line_index()?
    } else {
        indexes
            .entry(step.path.clone())
            .or_insert_with(|| {
                if let OriginKind::Slot {
                    live_source: Some(source),
                } = &step.kind
                {
                    return Some(Arc::new(LineIndex::new(source.clone())));
                }
                let source = match &step.root {
                    Some(root) => root.text_string(),
                    None => std::fs::read_to_string(&step.path).ok()?,
                };
                Some(Arc::new(LineIndex::new(source)))
            })
            .as_ref()?
    };
    index
        .source()
        .get(usize::from(step.range.start())..usize::from(step.range.end()))?;
    let (line, column) = index.position_utf16(step.range.start().into());
    Some((line + 1, column + 1))
}

fn short_name(name: &str) -> &str {
    name.rsplit('\\').next().unwrap_or(name)
}

fn short_type(ty: &Type) -> Option<String> {
    if ty.is_unknown() {
        return None;
    }
    let full = ty.to_string();
    let short = if full.contains(['<', '{', '(']) {
        full
    } else {
        full.split('|')
            .map(short_name)
            .collect::<Vec<_>>()
            .join("|")
    };
    (short.len() <= 64).then_some(short)
}

fn inline_code(text: &str) -> String {
    let text = text.replace(['\r', '\n'], " ").replace('`', "ˋ");
    format!("`{text}`")
}
