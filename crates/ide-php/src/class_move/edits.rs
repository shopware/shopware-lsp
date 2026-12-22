use std::collections::{BTreeMap, HashSet};

use super::Move;
use swlsp_lsp::{Context, ProviderResult, TextDocument};
use swlsp_parser_php::{query, syntax::*};
use swlsp_php_resolver::{ImportKind, NameContext, parse_use_declaration};
use swlsp_php_semantic::{Document, Flags, NameKind, ScopeKind, Snapshot, SymbolKind};
use swlsp_rewrite::{Builder, Edit};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

pub(super) fn plan(
    ctx: &Context,
    change: &Move,
    doc: &TextDocument,
    snapshot: &Snapshot,
    document: &Document,
    root: &SyntaxNode,
    moving: bool,
) -> ProviderResult<Option<Vec<Edit>>> {
    let Some((new_ns, new_name)) = change.new.rsplit_once('\\') else {
        return Ok(None);
    };
    let Some((old_ns, old_name)) = change.old.rsplit_once('\\') else {
        return Ok(None);
    };
    let source = doc.source();
    let mut builder = Builder::new(source);
    let mut replacements: BTreeMap<(TextSize, TextSize), String> = BTreeMap::new();
    if moving {
        let mut types = document
            .symbols
            .iter()
            .filter(|s| s.is_class_like() && !s.flags.has(Flags::SYNTHETIC));
        let Some(class) = types.next() else {
            return Ok(None);
        };
        if types.next().is_some()
            || class.fully_qualified.as_str() != change.old
            || document
                .symbols
                .iter()
                .any(|s| matches!(s.kind, SymbolKind::Function | SymbolKind::GlobalConstant))
        {
            return Ok(None);
        }
        let namespaces = query::nodes(root, &[PHP_NAMESPACE]);
        let [ns] = namespaces.as_slice() else {
            return Ok(None);
        };
        let Some(name) = ns.child_node_of_kind(PHP_NAME) else {
            return Ok(None);
        };
        if old_ns != new_ns {
            preserve_namespace_members(ctx, snapshot, document, root, &mut replacements)?;
            builder.replace_range(name.range_trimmed_trivia(), new_ns)?;
        }
        if old_name != new_name {
            if document.scopes.iter().any(|scope| {
                scope
                    .imports
                    .classes
                    .contains_key(new_name.to_ascii_lowercase().as_str())
            }) {
                return Ok(None);
            }
            builder.replace_range(class.selection_range, new_name)?;
        }
    } else if document.symbols.iter().any(|s| {
        s.is_class_like()
            && (s.fully_qualified.eq_ignore_ascii_case(&change.new)
                || s.fully_qualified.eq_ignore_ascii_case(&change.old))
    }) {
        return Ok(None);
    }
    for node in query::use_declarations(root) {
        ctx.check()?;
        if !imports(&mut builder, source, &node, change, old_name, new_name)? {
            return Ok(None);
        }
    }
    swlsp_php::visit_class_sites(document, root, source, |site| {
        let spelling = &source[site.range];
        let replacement = if site.target.eq_ignore_ascii_case(&change.old) {
            if site.imported && !spelling.contains('\\') {
                return;
            }
            if moving && !spelling.contains('\\') {
                new_name.to_owned()
            } else {
                format!("\\{}", change.new)
            }
        } else if moving && old_ns != new_ns && !site.imported && !spelling.starts_with('\\') {
            if site.phpdoc && snapshot.class_views(&site.target).is_empty() {
                return;
            }
            format!("\\{}", site.target)
        } else {
            return;
        };
        if spelling != replacement {
            replacements.insert((site.range.start(), site.range.end()), replacement);
        }
    });
    for ((start, end), text) in replacements {
        builder.replace_range(TextRange::new(start, end), text)?;
    }
    let edits = builder.finish()?;
    if !edits.is_empty()
        && (!doc.parse_errors().is_empty()
            || !swlsp_parser_php::parse(&swlsp_rewrite::apply(source, &edits)?)
                .errors
                .is_empty())
    {
        return Ok(None);
    }
    Ok(Some(edits))
}

fn imports(
    builder: &mut Builder,
    source: &str,
    node: &SyntaxNode,
    change: &Move,
    old: &str,
    new: &str,
) -> ProviderResult<bool> {
    let Some(list) = query::use_items(node) else {
        return Ok(false);
    };
    let grouped = node.child_token_of_kind(TK_OPEN_BRACE).is_some();
    let mut expanded = Vec::new();
    let mut changed = false;
    for item in list.items {
        let values = parse_use_declaration(&item.text);
        let [import] = values.as_slice() else {
            return Ok(false);
        };
        if import.kind != ImportKind::Class || !import.target.eq_ignore_ascii_case(&change.old) {
            if grouped {
                expanded.push(item.text);
            }
            continue;
        }
        changed = true;
        let explicit = item.range.end() > item.name_range.end();
        let alias = if explicit || old != new {
            import.alias.as_str()
        } else {
            ""
        };
        let mut target = change.new.clone();
        if !alias.is_empty() {
            target.push_str(" as ");
            target.push_str(alias);
        }
        if grouped {
            expanded.push(format!("use {target};"));
        } else if explicit {
            builder.replace_range(item.name_range, &change.new)?;
        } else {
            builder.replace_range(item.name_range, target)?;
        }
    }
    if grouped && changed {
        let range = node.range_trimmed_trivia();
        if node.children_with_tokens().any(|t| {
            matches!(t.kind(), TK_BLOCK_COMMENT | TK_LINE_COMMENT)
                && t.text_range().start() >= range.start()
                && t.text_range().end() <= range.end()
        }) {
            return Ok(false);
        }
        let prefix = source.get(..usize::from(range.start())).unwrap_or_default();
        let indent = prefix
            .rsplit('\n')
            .next()
            .filter(|s| s.trim().is_empty())
            .unwrap_or_default();
        let newline = if source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        builder.replace_range(range, expanded.join(&format!("{newline}{indent}")))?;
    }
    Ok(true)
}

// Unqualified functions and constants try the current namespace before
// falling back to the global definition. Pin a known local target when
// moving the caller, leaving imports and ordinary global calls intact.
fn preserve_namespace_members(
    ctx: &Context,
    snapshot: &Snapshot,
    document: &Document,
    root: &SyntaxNode,
    replacements: &mut BTreeMap<(TextSize, TextSize), String>,
) -> ProviderResult<()> {
    let Some(scope) = document
        .scopes
        .iter()
        .find(|s| s.kind == ScopeKind::Namespace)
    else {
        return Ok(());
    };
    let class_ranges: HashSet<TextRange> = document
        .references
        .iter()
        .filter(|r| r.kind == NameKind::Class && !r.origin.is_literal())
        .map(|r| r.range)
        .collect();
    let resolver = NameContext::with_imports(scope.namespace.clone(), &scope.imports);
    for node in root.descendants().filter(|n| n.kind() == PHP_NAME) {
        ctx.check()?;
        let range = node.range_trimmed_trivia();
        if class_ranges.contains(&range) {
            continue;
        }
        let function = node.parent().is_some_and(|parent| {
            parent.kind() == PHP_FUNCTION_CALL && parent.children().next().as_ref() == Some(&node)
        });
        if !function && !query::is_constant_reference(&node) {
            continue;
        }
        let name = query::name_value(&node);
        if name.starts_with('\\') {
            continue;
        }
        // A qualified function or constant can use a namespace import.
        // That prefix still resolves through the same import after the move.
        if let Some((prefix, _)) = name.split_once('\\')
            && scope
                .imports
                .classes
                .contains_key(prefix.to_ascii_lowercase().as_str())
        {
            continue;
        }
        let names = if function {
            resolver.resolve_function(&name)
        } else {
            resolver.resolve_constant(&name)
        };
        let Some(first) = names.first() else { continue };
        let qualified = name.contains('\\');
        if !qualified && names.len() == 1 {
            continue;
        }
        let local = if function {
            !snapshot.function_views(first).is_empty()
        } else {
            !snapshot.constant_views(first).is_empty()
        };
        if qualified || local {
            replacements.insert((range.start(), range.end()), format!("\\{first}"));
        }
    }
    Ok(())
}
