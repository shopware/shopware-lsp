//! Compact persistence helpers for the workspace symbol catalog:
//! prefix-tree container interning, domain interning, compact alias encoding,
//! and reusable zero-allocation FTS search-text construction.

use std::collections::HashMap;
use std::ops::Range;

use rusqlite::Connection;

use swlsp_store::{Result, ResultExt};

use super::WorkspaceSymbol;

pub(super) const ALIAS_SEPARATOR: char = '\u{1f}';
const ALIAS_SENTINEL_PHP_FQN: &str = "\u{02}";
const ALIAS_ESCAPE_PREFIX: char = '\u{03}';

const SEP_ROOT: i64 = 0;
const SEP_BACKSLASH: i64 = 1;
const SEP_MIDDOT: i64 = 2;
const MIDDOT_SEPARATOR: &str = " · ";
const CONTAINER_BATCH_SIZE: usize = 128;

/// Splits `value` on its rightmost `\` or `" · "` separator into
/// `(parent, sep_code, segment)`.
pub(super) fn split_container(value: &str) -> (&str, i64, &str) {
    let backslash = value.rfind('\\');
    let middot = value.rfind(MIDDOT_SEPARATOR);
    match (backslash, middot) {
        (Some(bs), Some(md)) if bs > md => (&value[..bs], SEP_BACKSLASH, &value[bs + 1..]),
        (_, Some(md)) => (
            &value[..md],
            SEP_MIDDOT,
            &value[md + MIDDOT_SEPARATOR.len()..],
        ),
        (Some(bs), None) => (&value[..bs], SEP_BACKSLASH, &value[bs + 1..]),
        (None, None) => ("", SEP_ROOT, value),
    }
}

/// Cached `(name -> id)` tables for `workspace_symbol_containers` and
/// `workspace_symbol_domains`, split into committed entries and entries
/// inserted by the in-flight SQLite mutation so a rollback never leaks IDs.
#[derive(Default)]
pub(super) struct InternCache {
    pub(super) containers: HashMap<String, i64>,
    pub(super) domains: HashMap<String, i64>,
}

impl InternCache {
    pub(super) fn clear(&mut self) {
        self.containers.clear();
        self.containers.shrink_to_fit();
        self.domains.clear();
        self.domains.shrink_to_fit();
    }

    pub(super) fn is_empty(&self) -> bool {
        self.containers.is_empty() && self.domains.is_empty()
    }

    pub(super) fn merge(&mut self, other: Self) {
        self.containers.extend(other.containers);
        self.domains.extend(other.domains);
    }
}

/// Interns `value` in `workspace_symbol_containers`, splitting PHP namespaces
/// and `" · "` framework prefixes into shared ancestor rows. Returns `0` for
/// the empty container.
pub(super) fn intern_container(
    connection: &Connection,
    committed: &HashMap<String, i64>,
    pending: &mut HashMap<String, i64>,
    value: &str,
) -> Result<i64> {
    if value.is_empty() {
        return Ok(0);
    }
    if let Some(&id) = committed.get(value).or_else(|| pending.get(value)) {
        return Ok(id);
    }
    let (parent, sep, segment) = split_container(value);
    let parent_id = if parent.is_empty() {
        0
    } else {
        intern_container(connection, committed, pending, parent)?
    };
    let id = match connection
        .prepare_cached(
            "SELECT id FROM workspace_symbol_containers
             WHERE parent_id = ? AND sep = ? AND segment = ?",
        )?
        .query_row(rusqlite::params![parent_id, sep, segment], |row| {
            row.get::<_, i64>(0)
        }) {
        Ok(id) => id,
        Err(rusqlite::Error::QueryReturnedNoRows) => {
            connection
                .prepare_cached(
                    "INSERT INTO workspace_symbol_containers(parent_id, sep, segment)
                     VALUES (?, ?, ?)",
                )?
                .execute(rusqlite::params![parent_id, sep, segment])
                .context("insert workspace symbol container")?;
            connection.last_insert_rowid()
        }
        Err(error) => return Err(error).context("lookup workspace symbol container"),
    };
    pending.insert(value.to_owned(), id);
    Ok(id)
}

/// Interns `value` in `workspace_symbol_domains`. Returns `0` for empty domain.
pub(super) fn intern_domain(
    connection: &Connection,
    committed: &HashMap<String, i64>,
    pending: &mut HashMap<String, i64>,
    value: &str,
) -> Result<i64> {
    if value.is_empty() {
        return Ok(0);
    }
    if let Some(&id) = committed.get(value).or_else(|| pending.get(value)) {
        return Ok(id);
    }
    let id = match connection
        .prepare_cached("SELECT id FROM workspace_symbol_domains WHERE name = ?")?
        .query_row([value], |row| row.get::<_, i64>(0))
    {
        Ok(id) => id,
        Err(rusqlite::Error::QueryReturnedNoRows) => {
            connection
                .prepare_cached("INSERT INTO workspace_symbol_domains(name) VALUES (?)")?
                .execute([value])
                .context("insert workspace symbol domain")?;
            connection.last_insert_rowid()
        }
        Err(error) => return Err(error).context("lookup workspace symbol domain"),
    };
    pending.insert(value.to_owned(), id);
    Ok(id)
}

#[derive(Clone)]
struct ContainerNode {
    parent_id: i64,
    sep: i64,
    segment: String,
}

/// Resolves the full container strings for `ids` by batch-loading their
/// ancestor chains from `workspace_symbol_containers`.
pub(super) fn load_container_names(
    connection: &Connection,
    ids: &[i64],
) -> Result<HashMap<i64, String>> {
    let mut nodes: HashMap<i64, ContainerNode> = HashMap::new();
    let mut pending: Vec<i64> = ids.iter().copied().filter(|&id| id > 0).collect();
    pending.sort_unstable();
    pending.dedup();

    while !pending.is_empty() {
        let mut next_pending = Vec::new();
        for batch in pending.chunks(CONTAINER_BATCH_SIZE) {
            let placeholders = vec!["?"; batch.len()].join(",");
            let mut statement = connection.prepare_cached(&format!(
                "SELECT id, parent_id, sep, segment
                 FROM workspace_symbol_containers
                 WHERE id IN ({placeholders})"
            ))?;
            let rows =
                statement.query_map(rusqlite::params_from_iter(batch.iter().copied()), |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        ContainerNode {
                            parent_id: row.get(1)?,
                            sep: row.get(2)?,
                            segment: row.get(3)?,
                        },
                    ))
                })?;
            for row in rows {
                let (id, node) = row.context("load workspace symbol container")?;
                let parent_id = node.parent_id;
                nodes.insert(id, node);
                if parent_id > 0 && !nodes.contains_key(&parent_id) {
                    next_pending.push(parent_id);
                }
            }
        }
        next_pending.sort_unstable();
        next_pending.dedup();
        next_pending.retain(|id| !nodes.contains_key(id));
        pending = next_pending;
    }

    let mut resolved = HashMap::with_capacity(nodes.len());
    let mut chain = Vec::new();
    for &id in ids {
        if id <= 0 || resolved.contains_key(&id) {
            continue;
        }
        reconstruct_container(id, &nodes, &mut resolved, &mut chain);
    }
    Ok(resolved)
}

fn reconstruct_container(
    id: i64,
    nodes: &HashMap<i64, ContainerNode>,
    resolved: &mut HashMap<i64, String>,
    chain: &mut Vec<i64>,
) {
    chain.clear();
    let mut current = id;
    while current > 0 && !resolved.contains_key(&current) && !chain.contains(&current) {
        if !nodes.contains_key(&current) || chain.len() > 256 {
            break;
        }
        chain.push(current);
        current = nodes[&current].parent_id;
    }
    let mut built = if current > 0 {
        resolved.get(&current).cloned().unwrap_or_default()
    } else {
        String::new()
    };
    for &node_id in chain.iter().rev() {
        let node = &nodes[&node_id];
        append_segment(&mut built, node.sep, &node.segment);
        resolved.insert(node_id, built.clone());
    }
}

fn append_segment(out: &mut String, sep: i64, segment: &str) {
    match sep {
        SEP_BACKSLASH => out.push('\\'),
        SEP_MIDDOT => out.push_str(MIDDOT_SEPARATOR),
        _ => {}
    }
    out.push_str(segment);
}

/// All rows of `workspace_symbol_containers` loaded in memory for one FTS5
/// bulk rebuild, allowing O(1) lookup of each container's leaf name.
pub(super) struct ContainerLeafIndex {
    dense: Vec<Option<ContainerNode>>,
    sparse: HashMap<i64, ContainerNode>,
}

impl ContainerLeafIndex {
    pub(super) fn load(connection: &Connection) -> Result<Self> {
        let max_id: i64 = connection
            .query_row(
                "SELECT COALESCE(MAX(id), 0) FROM workspace_symbol_containers",
                [],
                |row| row.get(0),
            )
            .context("inspect workspace symbol containers")?;
        let count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM workspace_symbol_containers",
                [],
                |row| row.get(0),
            )
            .context("count workspace symbol containers")?;
        let dense_cap = if max_id > 0 && max_id <= count.saturating_mul(2).max(1024) {
            usize::try_from(max_id).unwrap_or(0) + 1
        } else {
            0
        };
        let mut dense = vec![None; dense_cap];
        let mut sparse = HashMap::new();
        let mut statement = connection
            .prepare("SELECT id, parent_id, sep, segment FROM workspace_symbol_containers")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                ContainerNode {
                    parent_id: row.get(1)?,
                    sep: row.get(2)?,
                    segment: row.get(3)?,
                },
            ))
        })?;
        for row in rows {
            let (id, node) = row.context("read workspace symbol container")?;
            if let Ok(index) = usize::try_from(id)
                && index < dense.len()
            {
                dense[index] = Some(node);
            } else {
                sparse.insert(id, node);
            }
        }
        Ok(Self { dense, sparse })
    }

    fn get(&self, id: i64) -> Option<&ContainerNode> {
        if id <= 0 {
            return None;
        }
        if let Ok(index) = usize::try_from(id)
            && let Some(slot) = self.dense.get(index)
        {
            return slot.as_ref();
        }
        self.sparse.get(&id)
    }

    /// Returns `workspace_symbol_leaf_name` of container `id`, using `scratch`
    /// only in rare trailing-separator cases.
    pub(super) fn leaf_name<'a>(&'a self, id: i64, scratch: &'a mut String) -> &'a str {
        let Some(node) = self.get(id) else {
            return "";
        };
        // Fast path: the leaf segment itself contains at least one non-separator
        // character, so the full container's leaf lies strictly inside it.
        if !node.segment.is_empty()
            && node
                .segment
                .chars()
                .any(|character| !matches!(character, '\\' | '/' | '·' | ':'))
        {
            return workspace_symbol_leaf_name(&node.segment);
        }
        scratch.clear();
        let mut chain = Vec::new();
        let mut current = id;
        while let Some(item) = self.get(current) {
            chain.push(item);
            if item.parent_id <= 0 || chain.len() > 256 {
                break;
            }
            current = item.parent_id;
        }
        for item in chain.into_iter().rev() {
            append_segment(scratch, item.sep, &item.segment);
        }
        workspace_symbol_leaf_name(scratch)
    }
}

/// Encodes trimmed, deduplicated aliases compactly relative to `(name, container_name)`:
/// - skips aliases identical to `name` or `container_name` (already indexed & scored);
/// - replaces `"{container_name}\\{name}"` with a 1-byte sentinel.
pub(super) fn encode_workspace_symbol_aliases(
    name: &str,
    container_name: &str,
    aliases: &[String],
) -> String {
    let mut result = String::new();
    let mut seen: Vec<&str> = Vec::new();
    for alias in aliases {
        let alias = alias.trim();
        if alias.is_empty()
            || alias == name
            || (!container_name.is_empty() && alias == container_name)
            || seen.contains(&alias)
        {
            continue;
        }
        if !seen.is_empty() {
            result.push(ALIAS_SEPARATOR);
        }
        seen.push(alias);
        if is_php_fqn(alias, container_name, name) {
            result.push_str(ALIAS_SENTINEL_PHP_FQN);
        } else if alias == ALIAS_SENTINEL_PHP_FQN || alias.starts_with(ALIAS_ESCAPE_PREFIX) {
            result.push(ALIAS_ESCAPE_PREFIX);
            result.push_str(alias);
        } else {
            result.push_str(alias);
        }
    }
    result
}

fn is_php_fqn(alias: &str, container_name: &str, name: &str) -> bool {
    !container_name.is_empty()
        && alias.len() == container_name.len() + 1 + name.len()
        && alias.as_bytes()[container_name.len()] == b'\\'
        && alias.starts_with(container_name)
        && alias.ends_with(name)
}

/// Decodes aliases stored by [`encode_workspace_symbol_aliases`].
pub(super) fn decode_workspace_symbol_aliases(
    encoded: &str,
    name: &str,
    container_name: &str,
) -> Vec<String> {
    if encoded.is_empty() {
        return Vec::new();
    }
    encoded
        .split(ALIAS_SEPARATOR)
        .map(|token| {
            if token == ALIAS_SENTINEL_PHP_FQN {
                let mut fqn = String::with_capacity(container_name.len() + 1 + name.len());
                fqn.push_str(container_name);
                fqn.push('\\');
                fqn.push_str(name);
                fqn
            } else if let Some(escaped) = token.strip_prefix(ALIAS_ESCAPE_PREFIX) {
                escaped.to_owned()
            } else {
                token.to_owned()
            }
        })
        .collect()
}

/// Computes the FTS5 `search_text` from stored `(name, container_leaf, encoded_aliases)`
/// into a reusable [`SymbolText`] scratch buffer.
pub(super) fn index_text_into<'a>(
    scratch: &'a mut SymbolText,
    name: &str,
    container_leaf: &str,
    encoded_aliases: &str,
) -> &'a str {
    scratch.clear();
    scratch.add(name);
    if !container_leaf.is_empty() {
        scratch.add(container_leaf);
    }
    if !encoded_aliases.is_empty() {
        for token in encoded_aliases.split(ALIAS_SEPARATOR) {
            if token == ALIAS_SENTINEL_PHP_FQN {
                // `workspace_symbol_leaf_name("{container}\\{name}")` only emits
                // tokens already present in `name` or `container_leaf`.
                continue;
            }
            let raw = token.strip_prefix(ALIAS_ESCAPE_PREFIX).unwrap_or(token);
            let leaf = workspace_symbol_leaf_name(raw);
            if !leaf.is_empty() {
                scratch.add(leaf);
            }
        }
    }
    scratch.finish_str()
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn workspace_symbol_index_text(symbol: &WorkspaceSymbol) -> String {
    let mut text = SymbolText::default();
    text.add(&symbol.name);
    let container = workspace_symbol_leaf_name(&symbol.container_name);
    if !container.is_empty() {
        text.add(container);
    }
    for alias in &symbol.aliases {
        let leaf = workspace_symbol_leaf_name(alias);
        if !leaf.is_empty() {
            text.add(leaf);
        }
    }
    text.finish_str().to_owned()
}

/// The last non-empty segment separated by `\`, `/`, `·` or `:`.
pub(crate) fn workspace_symbol_leaf_name(value: &str) -> &str {
    let mut segment_start = 0;
    let mut last: Option<(usize, usize)> = None;
    for (index, character) in value.char_indices() {
        if matches!(character, '\\' | '/' | '·' | ':') {
            if segment_start < index {
                last = Some((segment_start, index));
            }
            segment_start = index + character.len_utf8();
        }
    }
    if segment_start < value.len() {
        last = Some((segment_start, value.len()));
    }
    match last {
        Some((start, end)) => value[start..end].trim(),
        None => value.trim(),
    }
}

#[cfg(test)]
pub(crate) fn workspace_symbol_search_text(values: &[&str]) -> String {
    let mut text = SymbolText::default();
    for value in values {
        text.add(value);
    }
    text.finish_str().to_owned()
}

/// Deduplicated, ordered search terms: every identifier word plus every
/// word-boundary suffix of each identifier, so `ConfigService` matches
/// `SystemConfigService` through FTS prefix queries.
#[derive(Default)]
pub(super) struct SymbolText {
    arena: String,
    values: Vec<Range<usize>>,
    chunk_words: Vec<Range<usize>>,
    joined: String,
    output: String,
}

impl SymbolText {
    pub(super) fn clear(&mut self) {
        self.arena.clear();
        self.values.clear();
        self.chunk_words.clear();
        self.joined.clear();
        self.output.clear();
    }

    pub(super) fn add(&mut self, value: &str) {
        let mut start = None;
        for (index, character) in value.char_indices() {
            if character.is_alphabetic() || character.is_numeric() {
                start.get_or_insert(index);
                continue;
            }
            if let Some(chunk_start) = start.take() {
                self.add_chunk(&value[chunk_start..index]);
            }
        }
        if let Some(chunk_start) = start {
            self.add_chunk(&value[chunk_start..]);
        }
    }

    fn add_chunk(&mut self, chunk: &str) {
        self.chunk_words.clear();
        self.joined.clear();
        for_each_identifier_word(chunk, |word| {
            let start = self.joined.len();
            push_lowercase(&mut self.joined, word);
            let end = self.joined.len();
            self.chunk_words.push(start..end);
        });
        let word_count = self.chunk_words.len();
        for index in 0..word_count {
            let range = self.chunk_words[index].clone();
            self.push_joined(range);
        }
        if word_count < 2 {
            return;
        }
        let total_len = self.joined.len();
        for index in 0..word_count - 1 {
            let start = self.chunk_words[index].start;
            self.push_joined(start..total_len);
        }
    }

    fn push_joined(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        let candidate = &self.joined[range.clone()];
        if self
            .values
            .iter()
            .any(|existing| &self.arena[existing.clone()] == candidate)
        {
            return;
        }
        let start = self.arena.len();
        self.arena.push_str(candidate);
        self.values.push(start..self.arena.len());
    }

    pub(super) fn finish_str(&mut self) -> &str {
        self.output.clear();
        for (index, range) in self.values.iter().enumerate() {
            if index > 0 {
                self.output.push(' ');
            }
            self.output.push_str(&self.arena[range.clone()]);
        }
        &self.output
    }
}

fn push_lowercase(out: &mut String, value: &str) {
    if value.is_ascii() {
        out.reserve(value.len());
        for byte in value.bytes() {
            out.push(byte.to_ascii_lowercase() as char);
        }
        return;
    }
    for character in value.chars() {
        for lower in character.to_lowercase() {
            out.push(lower);
        }
    }
}

/// Calls `visit` with each word split on non-alphanumerics, lower-to-upper
/// transitions, acronym boundaries (`XMLHttp` -> `XML`, `Http`) and
/// letter/digit transitions.
fn for_each_identifier_word<'a>(value: &'a str, mut visit: impl FnMut(&'a str)) {
    let mut iter = value.char_indices().peekable();
    let mut start: Option<usize> = None;
    let mut previous: Option<char> = None;
    while let Some((index, current)) = iter.next() {
        if !(current.is_alphabetic() || current.is_numeric()) {
            if let Some(word_start) = start.take() {
                visit(&value[word_start..index]);
            }
            previous = None;
            continue;
        }
        let Some(word_start) = start else {
            start = Some(index);
            previous = Some(current);
            continue;
        };
        let prev = previous.expect("previous char set with word start");
        let next_lower = iter.peek().is_some_and(|&(_, next)| next.is_lowercase());
        let boundary = (current.is_uppercase() && prev.is_lowercase())
            || (current.is_uppercase() && prev.is_uppercase() && next_lower)
            || (current.is_numeric() != prev.is_numeric());
        if boundary {
            visit(&value[word_start..index]);
            start = Some(index);
        }
        previous = Some(current);
    }
    if let Some(word_start) = start {
        visit(&value[word_start..]);
    }
}

/// Splits identifiers into words on non-alphanumerics, lower-to-upper
/// transitions, acronym boundaries (`XMLHttp` -> `XML`, `Http`) and
/// letter/digit transitions.
pub(crate) fn identifier_words(value: &str) -> Vec<&str> {
    let mut words = Vec::new();
    for_each_identifier_word(value, |word| words.push(word));
    words
}
