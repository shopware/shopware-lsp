//! Services that are kept in step with their controller.
//!
//! A comment names the controller a service file is generated from:
//!
//! ```ts
//! /**
//!  * @admin-api-client Swag\Example\Controller\SyncController
//!  */
//! ```
//!
//! A file with several controllers has one such line for each.
//!
//! The methods that carry the route they request in their comment
//! (`POST /api/…`, as the generator writes it) are generated, with the types
//! they name. Everything else in the file is written by hand and stays as it
//! is, and an action a method written by hand requests is not generated.

use std::collections::HashMap;
use std::ops::Range;

use swlsp_admin::{api_request, api_route_is_requested};
use swlsp_lsp::{BoxError, TextDocument};
use swlsp_parser_js::query as jsquery;
use swlsp_parser_js::syntax::{
    JS_BLOCK, JS_FUNCTION, JS_METHOD, JS_TYPE_DECLARATION, TK_CLOSE_BRACE, TK_IDENTIFIER,
};
use swlsp_parser_php::query as phpquery;
use swlsp_php::PhpIndex;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};
use swlsp_textutil::uppercase_first;

use super::action::{api_service_in_scope, is_class};
use super::generate::{Flavour, Style, Types, methods_source, service_source};
use crate::diagnostics::{ApiAction, ApiController, api_controller};

pub(crate) const CLIENT_TAG: &str = "@admin-api-client";

/// The controller a service file is generated from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ClientTag {
    /// The class with its namespace; empty when the tag names none.
    pub controller: String,
    /// The class name, or the tag without one.
    pub range: TextRange,
    /// The comment the tag is in.
    comment: Range<usize>,
}

/// The tags of a service file: one for each controller it covers.
pub(crate) fn client_tags(root: &SyntaxNode, source: &str) -> Vec<ClientTag> {
    if !source.contains(CLIENT_TAG) {
        return Vec::new();
    }
    root.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind().is_trivia() && token.text().contains(CLIENT_TAG))
        .flat_map(|token| {
            let start = usize::from(token.text_range().start());
            let comment = start..usize::from(token.text_range().end());
            token
                .text()
                .match_indices(CLIENT_TAG)
                .filter_map(|(at, _)| tag_at(token.text(), start, at, comment.clone()))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The tag at `at` of a comment that starts at `start` of the file.
fn tag_at(text: &str, start: usize, at: usize, comment: Range<usize>) -> Option<ClientTag> {
    let end = at + CLIENT_TAG.len();
    let after = &text[end..];
    // `@admin-api-clients` is another tag.
    if after.starts_with(|next: char| next.is_alphanumeric() || next == '-') {
        return None;
    }
    let line = after.lines().next().unwrap_or_default();
    let name = line.trim().trim_end_matches("*/").trim_end();
    let name = name.split_whitespace().next().unwrap_or_default();
    let range = if name.is_empty() {
        at..end
    } else {
        let begin = end + line.find(name)?;
        begin..begin + name.len()
    };
    Some(ClientTag {
        controller: name.trim_start_matches('\\').to_owned(),
        range: text_range(start + range.start..start + range.end),
        comment,
    })
}

/// `A`, `A and B`, `A, B and C`
pub(crate) fn joined(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [name] => (*name).to_owned(),
        [names @ .., last] => format!("{} and {last}", names.join(", ")),
    }
}

/// The controller `class_name` as it is saved on disk; `None` when there is
/// no such class or it has no Admin API actions.
pub(crate) fn controller_named(php: &PhpIndex, class_name: &str) -> Option<ApiController> {
    let symbol = php
        .semantic_snapshot()
        .classes(class_name)
        .into_iter()
        .next()?;
    let source = std::fs::read_to_string(&*symbol.path).ok()?;
    let document = TextDocument::new(swlsp_uriutil::file_uri(&symbol.path), &source, 0);
    let state = swlsp_lsp_phpanalysis::for_document(php, &document)
        .ok()
        .flatten()?;
    let short = class_name.rsplit('\\').next().unwrap_or(class_name);
    phpquery::classes(&document.root()?)
        .into_iter()
        .filter(|class| phpquery::class_name(class).eq_ignore_ascii_case(short))
        .find_map(|class| api_controller(&state.document, &state.snapshot, &class))
}

/// The controllers of `tags`, each once; the first tag that names none
/// otherwise.
pub(crate) fn client_controllers(
    tags: &[ClientTag],
    find: impl Fn(&str) -> Option<ApiController>,
) -> Result<Vec<ApiController>, &ClientTag> {
    let mut controllers: Vec<ApiController> = Vec::new();
    for tag in tags {
        let controller = find(&tag.controller).ok_or(tag)?;
        if !controllers
            .iter()
            .any(|known| known.qualified_name == controller.qualified_name)
        {
            controllers.push(controller);
        }
    }
    Ok(controllers)
}

/// Whether a service file belongs to the Administration itself.
fn flavour_of(path: &str) -> Flavour {
    let path = path.replace('\\', "/");
    if path.contains("/Administration/Resources/app/administration/src/core/service/")
        || path.contains("/administration/Resources/app/administration/src/core/service/")
    {
        Flavour::Core
    } else {
        Flavour::Extension
    }
}

/// How a service file differs from its controller, and its source without
/// the difference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ClientUpdate {
    pub source: String,
    /// The file declares no service yet.
    pub created: bool,
    /// The methods the file lacks, has outdated and has for no action.
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

impl ClientUpdate {
    /// `2 methods are missing, run() is outdated`
    pub(crate) fn summary(&self) -> String {
        let part = |names: &[String], one: &str, many: &str| match names {
            [] => None,
            [name] => Some(format!("{name}() {one}")),
            [first, second] => Some(format!("{first}() and {second}() {many}")),
            _ => Some(format!("{} methods {many}", names.len())),
        };
        [
            part(&self.added, "is missing", "are missing"),
            part(&self.changed, "is outdated", "are outdated"),
            part(&self.removed, "has no action", "have no action"),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
    }
}

fn text_range(range: Range<usize>) -> TextRange {
    TextRange::new((range.start as u32).into(), (range.end as u32).into())
}

/// Text without what a formatter changes.
fn normalized(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            character if character.is_whitespace() => {}
            // Quotes of either kind, and optional semicolons.
            '"' => result.push('\''),
            ';' => {}
            ')' | ']' | '}' => {
                if result.ends_with(',') {
                    result.pop();
                }
                result.push(character);
            }
            // A union on lines of its own starts with one.
            '|' if result.ends_with([':', '=', '<', '(']) => {}
            _ => result.push(character),
        }
    }
    result
}

/// The words of `text` that can be names.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|character: char| {
        !(character.is_alphanumeric() || character == '_' || character == '$')
    })
    .filter(|word| !word.is_empty())
}

/// Whether the generator calls a type of `method` `name`.
fn is_type_of(name: &str, method: &str) -> bool {
    name.strip_prefix(uppercase_first(method).as_str())
        .is_some_and(|rest| matches!(rest, "Payload" | "Query" | "Response"))
}

/// A generated part of a service: a method with its comment, or a type.
struct Part {
    name: String,
    /// Whole lines.
    range: Range<usize>,
}

/// `range` widened to whole lines.
fn whole_lines(source: &str, range: Range<usize>) -> Range<usize> {
    let start = source[..range.start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let end = source[range.end..]
        .find('\n')
        .map_or(source.len(), |index| range.end + index + 1);
    start..end
}

/// `range` with the empty lines after it.
fn with_empty_lines(source: &str, range: &Range<usize>) -> Range<usize> {
    let mut end = range.end;
    while let Some(line) = source[end..].split_inclusive('\n').next() {
        if !line.trim().is_empty() || !line.ends_with('\n') {
            break;
        }
        end += line.len();
    }
    range.start..end
}

fn trimmed_range(node: &SyntaxNode) -> Range<usize> {
    let range = node.range_trimmed_trivia();
    range.start().into()..range.end().into()
}

/// The comment right before `start`.
fn comment_before(source: &str, start: usize) -> Option<Range<usize>> {
    let end = source[..start].trim_end().len();
    let comment = source[..end].strip_suffix("*/")?;
    Some(comment.rfind("/*")?..end)
}

/// Whether a comment names the route of an action.
fn names_route(comment: &str) -> bool {
    comment.lines().any(|line| {
        let mut words = line
            .trim_start_matches(|character: char| {
                character.is_whitespace() || "/*".contains(character)
            })
            .split_whitespace();
        words
            .next()
            .is_some_and(|verb| matches!(verb, "GET" | "POST" | "PUT" | "PATCH" | "DELETE"))
            && words.next().is_some_and(|path| path.starts_with("/api/"))
    })
}

/// The class of the service: the first after the tag.
fn service_class(root: &SyntaxNode, tag: Option<&ClientTag>) -> Option<SyntaxNode> {
    let classes: Vec<SyntaxNode> = jsquery::nodes(root, &[JS_FUNCTION])
        .into_iter()
        .filter(is_class)
        .collect();
    classes
        .iter()
        .find(|class| tag.is_some_and(|tag| trimmed_range(class).start >= tag.comment.end))
        .or(classes.first())
        .cloned()
}

/// The source of a tagged service file that matches `controllers`; `None`
/// when the file already does.
pub(crate) fn client_update(
    document: &TextDocument,
    controllers: &[ApiController],
) -> Result<Option<ClientUpdate>, BoxError> {
    let root = document.root().ok_or("the service has no syntax tree")?;
    let source = document.source();
    let tags = client_tags(&root, source);
    let path = swlsp_uriutil::path(&document.uri)?;
    let flavour = flavour_of(&path);
    let typed = !path.ends_with(".js");
    let Some(class) = service_class(&root, tags.first()) else {
        if !typed {
            return Err("only a TypeScript file can be generated".into());
        }
        // The generated class carries the tags: their comments go.
        let first = tags.first().map_or(source.len(), |tag| tag.comment.start);
        let mut text = source[..first].to_owned();
        text.push_str(&service_source(controllers, flavour));
        let mut after = String::new();
        let mut end = first;
        for tag in &tags {
            if tag.comment.end > end {
                after.push_str(source[end..tag.comment.start].trim_start());
                end = tag.comment.end;
            }
        }
        after.push_str(source[end..].trim_start());
        if !after.trim().is_empty() {
            text.push('\n');
            text.push_str(&after);
        }
        return Ok(Some(ClientUpdate {
            source: text,
            created: true,
            added: Vec::new(),
            changed: Vec::new(),
            removed: Vec::new(),
        }));
    };
    let body = class
        .children()
        .find(|child| child.kind() == JS_BLOCK)
        .ok_or("the service class has no body")?;

    // What was generated before.
    let mut old_methods: Vec<Part> = Vec::new();
    let mut used: Vec<String> = Vec::new();
    for member in body.children().filter(|child| child.kind() == JS_METHOD) {
        let Some(name) = jsquery::property_name(&member) else {
            continue;
        };
        let range = trimmed_range(&member);
        let line = whole_lines(source, range.clone()).start;
        match comment_before(source, line).filter(|comment| names_route(&source[comment.clone()])) {
            Some(comment) => old_methods.push(Part {
                name,
                range: whole_lines(source, comment.start..range.end),
            }),
            None => used.push(name),
        }
    }
    let in_old_method = |offset: usize| {
        old_methods
            .iter()
            .any(|method| method.range.contains(&offset))
    };
    let mut old_types: Vec<Part> = Vec::new();
    for declaration in jsquery::nodes(&root, &[JS_TYPE_DECLARATION]) {
        let range = trimmed_range(&declaration);
        let mut names = words(&source[range.clone()]);
        if names.next() != Some("export") || names.next() != Some("type") {
            continue;
        }
        let Some(name) = names.next() else {
            continue;
        };
        // Also the type a deleted method left behind.
        let left_behind = || {
            controllers
                .iter()
                .flat_map(|controller| &controller.actions)
                .any(|action| is_type_of(name, &action.method))
                && words(source).filter(|word| *word == name).count() == 1
        };
        if old_methods
            .iter()
            .any(|method| words(&source[method.range.clone()]).any(|word| word == name))
            || left_behind()
        {
            old_types.push(Part {
                name: name.to_owned(),
                range: whole_lines(source, range),
            });
        }
    }
    // The names the parts written by hand use.
    let by_hand: Vec<String> = root
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == TK_IDENTIFIER)
        .filter(|token| {
            let offset = usize::from(token.text_range().start());
            !in_old_method(offset) && !old_types.iter().any(|ty| ty.range.contains(&offset))
        })
        .map(|token| token.text().to_owned())
        .collect();

    // What is generated now.
    let requests: Vec<_> = jsquery::iter_calls(&class, &[])
        .filter(|call| !in_old_method(trimmed_range(call).start))
        .filter_map(|call| api_request(&call))
        .collect();
    let actions: Vec<&ApiAction> = controllers
        .iter()
        .flat_map(|controller| &controller.actions)
        .filter(|action| {
            !requests.iter().any(|request| {
                request.verb.eq_ignore_ascii_case(&action.verb)
                    && api_route_is_requested(&action.path, &request.path)
            })
        })
        .collect();
    let taken = by_hand
        .iter()
        .filter(|name| !old_types.iter().any(|ty| ty.name == **name))
        .cloned()
        .collect();
    let style = Style {
        typed,
        handle_response: api_service_in_scope(&root),
    };
    let mut types = Types::with_taken(taken);
    let methods = methods_source(actions, flavour, style, &mut types, &mut used);

    // Compared with the types they name, as those change with the payload
    // and the answer.
    let old_type_sources: HashMap<&str, &str> = old_types
        .iter()
        .map(|ty| (ty.name.as_str(), &source[ty.range.clone()]))
        .collect();
    let new_types: Vec<(String, String)> = types.sources();
    let new_type_sources: HashMap<&str, &str> = new_types
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let new_methods: Vec<(&String, &String)> = methods.names.iter().zip(&methods.sources).collect();
    let mut update = ClientUpdate {
        source: String::new(),
        created: false,
        added: Vec::new(),
        changed: Vec::new(),
        removed: old_methods
            .iter()
            .filter(|old| !methods.names.contains(&old.name))
            .map(|old| old.name.clone())
            .collect(),
    };
    let mut method_texts: Vec<&str> = Vec::new();
    for (name, text) in new_methods {
        let old = old_methods
            .iter()
            .find(|old| old.name == *name)
            .map(|old| &source[old.range.clone()]);
        let Some(old) = old else {
            update.added.push(name.clone());
            method_texts.push(text);
            continue;
        };
        if signature(old, &old_type_sources) == signature(text, &new_type_sources) {
            method_texts.push(old);
        } else {
            update.changed.push(name.clone());
            method_texts.push(text);
        }
    }
    if update.added.is_empty() && update.changed.is_empty() && update.removed.is_empty() {
        return Ok(None);
    }

    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    // The methods, where the first one was.
    let block = method_texts
        .iter()
        .map(|text| text.trim_end_matches('\n'))
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut removals = old_methods
        .iter()
        .map(|method| with_empty_lines(source, &method.range));
    if let Some(first) = removals.next() {
        let mut last_end = first.end;
        let rest: Vec<Range<usize>> = removals.collect();
        if let Some(last) = rest.last() {
            last_end = last.end;
        }
        // Only consecutive methods leave the end of the class behind them.
        let consecutive = std::iter::once(&first)
            .chain(&rest)
            .zip(&rest)
            .all(|(before, after)| before.end == after.start);
        let after = if consecutive { last_end } else { first.end };
        let closes = source[after..].trim_start().starts_with('}');
        let text = match (block.is_empty(), closes) {
            (true, _) => String::new(),
            (false, true) => format!("{block}\n"),
            (false, false) => format!("{block}\n\n"),
        };
        edits.push((first, text));
        edits.extend(rest.into_iter().map(|range| (range, String::new())));
    } else if !block.is_empty() {
        let close = body
            .children_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.kind() == TK_CLOSE_BRACE)
            .last()
            .ok_or("the service class is not closed")?;
        let close = usize::from(close.text_range().start());
        let line = source[..close].rfind('\n').map_or(0, |index| index + 1);
        let own_line = source[line..close].trim().is_empty();
        let empty = body.children().next().is_none();
        edits.push(if own_line {
            let gap = if empty { "" } else { "\n" };
            (line..line, format!("{gap}{block}\n"))
        } else {
            (close..close, format!("\n{block}\n"))
        });
    }
    // The types, where the first one was or before the class.
    let mut type_texts = String::new();
    for (name, text) in &new_types {
        let unchanged = old_type_sources
            .get(name.as_str())
            .filter(|old| normalized(old) == normalized(text));
        let text = unchanged.copied().unwrap_or(text);
        type_texts.push_str(text.trim_end());
        type_texts.push_str("\n\n");
    }
    let mut removals = old_types
        .iter()
        // A type the parts written by hand still use stays.
        .filter(|ty| new_type_sources.contains_key(ty.name.as_str()) || !by_hand.contains(&ty.name))
        .map(|ty| with_empty_lines(source, &ty.range));
    if let Some(first) = removals.next() {
        edits.push((first, type_texts));
        edits.extend(removals.map(|range| (range, String::new())));
    } else if !type_texts.is_empty() {
        let statement = class
            .ancestors()
            .take_while(|ancestor| ancestor.parent().is_some())
            .last()
            .unwrap_or_else(|| class.clone());
        let start = trimmed_range(&statement).start;
        let start = comment_before(source, start).map_or(start, |comment| comment.start);
        edits.push((start..start, type_texts));
    }
    edits.sort_by_key(|(range, _)| std::cmp::Reverse((range.start, range.end)));
    let mut text = source.to_owned();
    for (range, replacement) in edits {
        text.replace_range(range, &replacement);
    }
    update.source = text;
    Ok(Some(update))
}

/// A method and the types it names, comparable.
fn signature(method: &str, types: &HashMap<&str, &str>) -> String {
    let mut seen: Vec<&str> = Vec::new();
    let mut result = normalized(method);
    for word in words(method) {
        if let Some(text) = types.get(word)
            && !seen.contains(&word)
        {
            seen.push(word);
            result.push_str(&normalized(text));
        }
    }
    result
}

/// The one replacement that turns `before` into `after`.
pub(crate) fn replacement(before: &str, after: &str) -> (TextRange, String) {
    let prefix: usize = before
        .chars()
        .zip(after.chars())
        .take_while(|(left, right)| left == right)
        .map(|(character, _)| character.len_utf8())
        .sum();
    let suffix: usize = before[prefix..]
        .chars()
        .rev()
        .zip(after[prefix..].chars().rev())
        .take_while(|(left, right)| left == right)
        .map(|(character, _)| character.len_utf8())
        .sum();
    (
        text_range(prefix..before.len() - suffix),
        after[prefix..after.len() - suffix].to_owned(),
    )
}
