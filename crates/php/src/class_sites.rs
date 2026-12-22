//! Candidate files for PHP class moves. The semantic reverse index has no
//! entries for unused imports, PHPDoc-only uses or unresolved class names.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use swlsp_indexer::{ParsedFile, Result};
use swlsp_parser_php::syntax::TK_BLOCK_COMMENT;
use swlsp_php_resolver::NameContext;
use swlsp_php_semantic::{
    Attribute, AttributeValueKind, Document, NameKind, ScopeKind, SymbolKind,
};
use swlsp_syntax::{
    SyntaxNode, TextRange, TextSize,
    rowan::{NodeOrToken, WalkEvent},
};

use crate::PhpIndex;

pub struct ClassSite {
    pub range: TextRange,
    pub target: String,
    pub imported: bool,
    pub phpdoc: bool,
}

/// Resolve names against the namespace and aliases of their source scope.
/// The imported prefix can itself be a namespace alias.
pub fn visit_class_sites(
    document: &Document,
    root: &SyntaxNode,
    source: &str,
    mut visit: impl FnMut(ClassSite),
) {
    let scopes: Vec<_> = document
        .scopes
        .iter()
        .filter(|s| matches!(s.kind, ScopeKind::Namespace | ScopeKind::File))
        .map(|scope| {
            (
                scope,
                NameContext::with_imports(scope.namespace.clone(), &scope.imports),
            )
        })
        .collect();
    let mut record = |range: TextRange, name: &str, phpdoc: bool| {
        if name.is_empty()
            || ["self", "static", "parent"]
                .iter()
                .any(|key| name.eq_ignore_ascii_case(key))
        {
            return;
        }
        let Some((scope, context)) = scopes
            .iter()
            .rev()
            .find(|(s, _)| s.range.contains_range(range))
        else {
            return;
        };
        let head = name.split('\\').next().unwrap_or_default();
        let imported = scope
            .imports
            .classes
            .contains_key(head.to_ascii_lowercase().as_str());
        let target = context.resolve_class(name);
        visit(ClassSite {
            range,
            target,
            imported,
            phpdoc,
        });
    };
    for r in &document.references {
        if r.kind == NameKind::Class && !r.origin.is_literal() {
            let range: std::ops::Range<usize> = r.range.into();
            if let Some(name) = source.get(range) {
                record(r.range, name, false);
            }
        }
    }
    let doc_offsets: Vec<TextSize> = source
        .match_indices("/**")
        .map(|(offset, _)| TextSize::from(offset as u32))
        .collect();
    if doc_offsets.is_empty() {
        return;
    }
    let mut walk = root.preorder_with_tokens();
    while let Some(event) = walk.next() {
        let WalkEvent::Enter(element) = event else {
            continue;
        };
        match element {
            NodeOrToken::Node(node) => {
                let range = node.text_range();
                let pos = doc_offsets.partition_point(|&offset| offset < range.start());
                if doc_offsets
                    .get(pos)
                    .is_none_or(|&offset| offset >= range.end())
                {
                    walk.skip_subtree();
                }
            }
            NodeOrToken::Token(token)
                if token.kind() == TK_BLOCK_COMMENT && token.text().starts_with("/**") =>
            {
                let text = token.text();
                swlsp_php_phpdoc::visit_type_names(text, |name| {
                    if !name.contains('\\')
                        && !name.starts_with(|c: char| c.is_uppercase() || c == '_')
                    {
                        return;
                    }
                    let offset = name.as_ptr() as usize - text.as_ptr() as usize;
                    let start = token.text_range().start() + TextSize::from(offset as u32);
                    record(TextRange::at(start, TextSize::of(name)), name, true);
                });
            }
            NodeOrToken::Token(_) => {}
        }
    }
}

fn is_vendor_file(path: &str, project_root: Option<&Path>) -> bool {
    let path = Path::new(path);
    let relative = project_root
        .and_then(|root| path.strip_prefix(root).ok())
        .unwrap_or(path);
    relative
        .components()
        .any(|part| part.as_os_str() == "vendor")
}

/// Only literal class strings and resolved X::class expressions have a
/// stable target. PHPUnit's className string is already fully qualified.
pub fn covered_classes(
    attributes: &[Attribute],
) -> impl Iterator<Item = std::borrow::Cow<'_, str>> {
    use std::borrow::Cow;
    attributes.iter().filter_map(|attribute| {
        if !attribute
            .name
            .eq_ignore_ascii_case(r"PHPUnit\Framework\Attributes\CoversClass")
        {
            return None;
        }
        let value = attribute.argument("className", 0)?;
        let class = match value.kind {
            AttributeValueKind::ClassConstant => {
                let (name, member) = value.value.rsplit_once("::")?;
                if !member.eq_ignore_ascii_case("class") {
                    return None;
                }
                Cow::Borrowed(name)
            }
            AttributeValueKind::String => {
                let mut name = crate::embedded::attribute_string(&value.expression)?;
                if name.starts_with('\\') {
                    name.remove(0);
                }
                Cow::Owned(name)
            }
            _ => return None,
        };
        (!class.is_empty()
            && !["self", "static", "parent"]
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&class)))
        .then_some(class)
    })
}

// A separate key in the class-site repository keeps navigation proportional
// to the number of tests, even for a class with thousands of normal uses.
fn coverage_key(name: &str) -> String {
    format!("@covers:{}", name.to_ascii_lowercase())
}

pub(crate) fn keys(
    file: &ParsedFile,
    document: &Document,
    project_root: Option<&Path>,
) -> Vec<String> {
    if is_vendor_file(file.path(), project_root) {
        return Vec::new();
    }
    let mut names = BTreeSet::new();
    for symbol in &document.symbols {
        if symbol.kind == SymbolKind::Class {
            names.extend(covered_classes(symbol.attributes()).map(|name| coverage_key(&name)));
        }
    }
    for scope in &document.scopes {
        if matches!(scope.kind, ScopeKind::File | ScopeKind::Namespace) {
            names.extend(
                scope
                    .imports
                    .classes
                    .values()
                    .filter(|s| s.contains('\\'))
                    .map(|s| s.to_ascii_lowercase()),
            );
        }
    }
    if let Some(tree) = file.syntax_tree() {
        let templates: HashSet<&str> = document
            .symbols
            .iter()
            .flat_map(|symbol| symbol.templates().iter().map(|t| t.name.as_str()))
            .collect();
        let source = tree.source();
        visit_class_sites(document, &tree.root(), source, |site| {
            // Class moves only operate on namespaced PSR-4 classes; skip
            // root-namespace builtins and declared `@template` names.
            if !site.target.contains('\\') {
                return;
            }
            if site.phpdoc
                && !templates.is_empty()
                && let Some(spelling) = source.get(std::ops::Range::<usize>::from(site.range))
                && !spelling.contains('\\')
                && templates.contains(spelling)
            {
                return;
            }
            names.insert(site.target.to_ascii_lowercase());
        });
    }
    names.into_iter().collect()
}

impl PhpIndex {
    pub fn coverage_paths(&self, name: &str) -> Result<Vec<String>> {
        self.site_paths(&coverage_key(name))
    }

    pub fn class_usage_paths(&self, name: &str) -> Result<Vec<String>> {
        self.site_paths(&name.to_ascii_lowercase())
    }

    fn site_paths(&self, key: &str) -> Result<Vec<String>> {
        Ok(self
            .inner
            .class_sites
            .get_values_with_paths(key)?
            .into_iter()
            .map(|(path, _)| path)
            .collect())
    }
}
