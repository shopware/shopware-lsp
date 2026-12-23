//! PHP member references in typed Twig templates.

use crate::{
    PhpAccessResolver, PhpUsageCatalog, PhpUsageReference, TWIG_LOOP_CONTEXT_CLASS,
    accessor_member_name_node, class_usage_references_in_document, php_usage_reference_key,
    php_usage_target_for_symbol, twig_attribute_name,
};
use std::collections::BTreeSet;
use swlsp_indexer::Result;
use swlsp_parser_twig::{query, syntax::TWIG_ACCESSOR};
use swlsp_php_semantic::SymbolKind;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt as _};
use swlsp_uriutil::filepath;

use super::{Records, TwigIndexer};

/// Direct class references (`enum()`, `@var`, `{% types %}`) plus member-name
/// spelling markers so PHP queries only re-verify candidate templates.
pub(super) fn php_usage_records(path: &str, root: &SyntaxNode) -> Records<PhpUsageCatalog> {
    let mut records = Records::new();
    for reference in class_usage_references_in_document(path, root) {
        let key = php_usage_reference_key(&reference);
        if key.is_empty() {
            continue;
        }
        records
            .entry(key.clone())
            .or_insert_with(|| PhpUsageCatalog {
                key,
                references: Vec::new(),
            })
            .references
            .push(reference);
    }
    // Member accesses depend on PHP inheritance and caller context, which can
    // change independently of the template. Index spellings by CST so queries
    // re-verify only matching templates against the live PHP snapshot.
    for accessor in query::iterate_nodes(root, &[TWIG_ACCESSOR]) {
        if let Some(node) = accessor_member_name_node(&accessor) {
            let name = node.text_string();
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            let key = if crate::loop_accessor_in_scope(&accessor) {
                loop_access_key(name)
            } else {
                access_key(name)
            };
            records.entry(key).or_default();
        }
    }
    records
}

fn access_key(name: &str) -> String {
    format!("access\0{}", name.to_ascii_lowercase())
}

fn loop_access_key(name: &str) -> String {
    format!("loop\0{}", name.to_ascii_lowercase())
}

fn is_member_target(target: &PhpUsageReference) -> bool {
    matches!(
        target.kind,
        SymbolKind::Method
            | SymbolKind::Property
            | SymbolKind::ClassConstant
            | SymbolKind::EnumCase
    ) && !target.member.is_empty()
}

struct MemberQuery<'a> {
    target: &'a PhpUsageReference,
    names: Vec<String>,
    key: String,
}

impl<'a> MemberQuery<'a> {
    fn new(target: &'a PhpUsageReference) -> Self {
        let mut names = vec![target.member.clone()];
        let shortcut = twig_attribute_name(&target.member);
        if target.kind == SymbolKind::Method && !shortcut.is_empty() {
            names.push(shortcut);
        }
        Self {
            target,
            names,
            key: php_usage_reference_key(target),
        }
    }

    fn collect_in_document(
        &self,
        path: &str,
        root: &SyntaxNode,
        resolver: &PhpAccessResolver<'_>,
        cancel: &impl Fn() -> bool,
        result: &mut Vec<PhpUsageReference>,
    ) {
        let mut prepared = None;
        for (step, accessor) in query::iterate_nodes(root, &[TWIG_ACCESSOR]).enumerate() {
            if (step & 63) == 0 && cancel() {
                return;
            }
            let Some(node) = accessor_member_name_node(&accessor) else {
                continue;
            };
            let text = node.text_string();
            let name = text.trim();
            if !self.names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                continue;
            }
            let local = prepared.get_or_insert_with(|| resolver.in_template(path, root));
            let Some(resolution) = local.resolve_accessor(path, root, &accessor) else {
                continue;
            };
            if resolution
                .members
                .iter()
                .filter_map(|m| php_usage_target_for_symbol(local.snapshot(), &m.symbol))
                .any(|r| php_usage_reference_key(&r) == self.key)
            {
                result.push(PhpUsageReference {
                    file_path: path.to_owned(),
                    access: name.to_owned(),
                    range: node.range_trimmed_trivia(),
                    ..self.target.clone()
                });
            }
        }
    }
}

/// Resolve only the accessors in `root` whose spelling can match `target`.
pub fn php_usages_in_document_for_target(
    path: &str,
    root: &SyntaxNode,
    resolver: &PhpAccessResolver<'_>,
    target: &PhpUsageReference,
    cancel: impl Fn() -> bool,
) -> Vec<PhpUsageReference> {
    if !is_member_target(target) {
        let key = php_usage_reference_key(target);
        return class_usage_references_in_document(path, root)
            .into_iter()
            .filter(|usage| php_usage_reference_key(usage) == key)
            .collect();
    }
    let query = MemberQuery::new(target);
    let mut result = Vec::new();
    query.collect_in_document(path, root, resolver, &cancel, &mut result);
    result
}

impl TwigIndexer {
    /// Recheck the indexed candidates against the current PHP graph and
    /// open templates. A spelling alone is never sufficient for an edit.
    pub fn current_php_usages(
        &self,
        target: &PhpUsageReference,
        cancel: impl Fn() -> bool,
    ) -> Result<Vec<PhpUsageReference>> {
        let Some(php) = self.php_index() else {
            return self.get_php_usage_references(target);
        };
        if !is_member_target(target) {
            return self.get_php_usage_references(target);
        }
        let query = MemberQuery::new(target);
        let include_loop = target
            .class
            .trim_start_matches('\\')
            .eq_ignore_ascii_case(TWIG_LOOP_CONTEXT_CLASS);
        let mut paths: BTreeSet<_> = self
            .open_template_paths()
            .into_iter()
            .map(|path| filepath::clean(&path))
            .collect();
        for name in &query.names {
            paths.extend(
                self.php_usages
                    .get_values_with_paths(&access_key(name))?
                    .into_iter()
                    .map(|(path, _)| filepath::clean(&path)),
            );
            if include_loop {
                paths.extend(
                    self.php_usages
                        .get_values_with_paths(&loop_access_key(name))?
                        .into_iter()
                        .map(|(path, _)| filepath::clean(&path)),
                );
            }
        }
        let resolver = PhpAccessResolver::new(Some(&php), Some(self));
        let mut result = Vec::new();
        for path in paths {
            if cancel() {
                return Ok(Vec::new());
            }
            let Some(root) = self.caller_root(&path, true) else {
                continue;
            };
            query.collect_in_document(&path, &root, &resolver, &cancel, &mut result);
        }
        Ok(result)
    }
}
