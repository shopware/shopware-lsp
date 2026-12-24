//! Resolve finite field inputs against PHP only when a caller needs them.
//! Enum case names are constructor arguments, never the serialized values.
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use swlsp_language::LanguageId;
use swlsp_lsp::{Context, WeakServer};
use swlsp_parser_php::query;
use swlsp_php::PhpIndex;
use swlsp_php_semantic::{Document, Snapshot, SymbolKind};
use swlsp_shopware_dal::{WriteChoice, WriteOptions};
use swlsp_uriutil::filepath::normalized_key;

pub(crate) struct OptionResolver {
    php: Option<PhpIndex>,
    server: Option<WeakServer>,
    live: AtomicU64,
}

#[derive(Default)]
pub(crate) struct ResolvedOptions {
    pub values: Vec<WriteChoice>,
    /// Unknown cases, unresolved constants and non-strict lists are still
    /// useful completions, but cannot establish that a value is invalid.
    pub enforced: bool,
}

impl OptionResolver {
    pub(crate) fn new(php: Option<PhpIndex>, server: Option<WeakServer>) -> Self {
        Self {
            php,
            server,
            live: AtomicU64::new(0),
        }
    }

    pub(crate) fn input_revision(&self) -> u64 {
        self.php
            .as_ref()
            .map_or(0, PhpIndex::revision)
            .wrapping_add(self.live.load(Ordering::Acquire))
    }

    pub(super) fn bump_live(&self) {
        self.live.fetch_add(1, Ordering::AcqRel);
    }

    pub fn resolve(&self, ctx: &Context, options: &WriteOptions) -> ResolvedOptions {
        let mut result = match options {
            WriteOptions::Enum {
                class,
                case,
                restriction,
            } => {
                let mut classes = referenced_classes(restriction);
                classes.push(class);
                let Some(php) = self.snapshot(ctx, &classes) else {
                    return ResolvedOptions::default();
                };
                let mut result = enum_cases(ctx, &php, class, case);
                if !restriction.is_empty() {
                    let subset = choices(ctx, Some(&php), restriction, true);
                    if subset.enforced {
                        result.values.retain(|v| subset.values.contains(v));
                    }
                }
                result
            }
            WriteOptions::Choices { values, strict } => {
                let php = self.snapshot(ctx, &referenced_classes(values));
                choices(ctx, php.as_deref(), values, *strict)
            }
        };
        result.values.sort_unstable();
        result.values.dedup();
        result.enforced &= !result.values.is_empty() && !ctx.is_cancelled();
        result
    }

    fn snapshot(&self, ctx: &Context, classes: &[&str]) -> Option<Arc<Snapshot>> {
        if classes.is_empty() {
            return None;
        }
        let php = self.php.as_ref()?;
        let mut snapshot = php.semantic_snapshot();
        let Some(server) = &self.server else {
            return Some(snapshot);
        };
        let docs = server.open_documents();
        if !docs.iter().any(|doc| doc.language == Some(LanguageId::Php)) {
            return Some(snapshot);
        }
        // Invalidate a renamed or removed declaration even when its old
        // name no longer occurs in the buffer. Also see new unsaved classes.
        let paths: Vec<_> = classes
            .iter()
            .flat_map(|name| snapshot.class_views(name))
            .map(|symbol| normalized_key(symbol.path()))
            .collect();
        for doc in docs {
            if ctx.is_cancelled() {
                return None;
            }
            if doc.language != Some(LanguageId::Php) {
                continue;
            }
            let Ok(path) = swlsp_uriutil::path(&doc.uri) else {
                continue;
            };
            let root = doc.root()?;
            if !paths.contains(&normalized_key(&path)) {
                // A file importing the enum cannot change its cases. Check
                // declarations once per open buffer before binding anything.
                struct Names(Vec<String>);
                let declared = doc.memoized_analysis(php.identity(), 0, || {
                    Names(
                        query::classes(&root)
                            .iter()
                            .map(query::class_name)
                            .collect(),
                    )
                });
                if !classes.iter().any(|name| {
                    let short = name.rsplit('\\').next().unwrap_or_default();
                    declared.0.iter().any(|s| s.eq_ignore_ascii_case(short))
                }) {
                    continue;
                }
            }
            // A raw binding has no workspace dependencies. It already knows
            // literal constants and enum backings without type inference.
            struct Declarations(Document);
            let binding = doc.memoized_analysis(php.identity(), 0, || {
                Declarations(php.bind_document(&path, i64::from(doc.version), &root, doc.source()))
            });
            snapshot = snapshot.with_declarations(&binding.0);
        }
        Some(snapshot)
    }
}

fn referenced_classes(values: &[WriteChoice]) -> Vec<&str> {
    let mut classes: Vec<_> = values
        .iter()
        .filter_map(|choice| match choice {
            WriteChoice::Constant { class, .. } => Some(class.as_str()),
            _ => None,
        })
        .collect();
    classes.sort_unstable();
    classes.dedup();
    classes
}

fn enum_cases(ctx: &Context, php: &Snapshot, class: &str, case: &str) -> ResolvedOptions {
    let classes = php.class_views(class);
    let [owner] = classes.as_slice() else {
        return ResolvedOptions::default();
    };
    if owner.kind() != SymbolKind::Enum {
        return ResolvedOptions::default();
    }
    let mut representative = false;
    let mut complete = true;
    let mut values = Vec::new();
    for member in php.member_views_of(owner.id()) {
        if ctx.is_cancelled() {
            return ResolvedOptions::default();
        }
        if member.kind() != SymbolKind::EnumCase {
            continue;
        }
        representative |= member.name() == case;
        if let Some(value) = member
            .enum_backing()
            .as_ref()
            .and_then(WriteChoice::literal)
        {
            values.push(value);
        } else {
            complete = false;
        }
    }
    if !representative {
        return ResolvedOptions::default();
    }
    ResolvedOptions {
        values,
        enforced: complete,
    }
}

fn choices(
    ctx: &Context,
    php: Option<&Snapshot>,
    choices: &[WriteChoice],
    strict: bool,
) -> ResolvedOptions {
    let values: Vec<_> = choices
        .iter()
        .take_while(|_| !ctx.is_cancelled())
        .filter_map(|choice| {
            let WriteChoice::Constant { class, name } = choice else {
                return Some(choice.clone());
            };
            let php = php?;
            let classes = php.class_views(class);
            let [owner] = classes.as_slice() else {
                return None;
            };
            let mut constants = php
                .member_views(owner.id(), name)
                .into_iter()
                .filter(|m| m.kind() == SymbolKind::ClassConstant && m.name() == name);
            let constant = constants.next()?;
            if constants.next().is_some() {
                return None;
            }
            let literal = WriteChoice::literal(&constant.materialize_stored().ty)?;
            // PHP string constants can contain escapes that the stored
            // literal type has not decoded. Do not treat them as exact.
            if matches!(&literal,WriteChoice::String(s) if s.contains('\\')) {
                return None;
            }
            Some(literal)
        })
        .collect();
    ResolvedOptions {
        enforced: strict && values.len() == choices.len(),
        values,
    }
}

impl ResolvedOptions {
    /// Only standard serializers which enforce strict choices can reject
    /// a literal. Avoid guessing when the declarations disagree on types.
    pub fn validates(&self, field: &swlsp_shopware_dal::Field) -> bool {
        use WriteChoice::*;
        self.enforced
            && match field.type_.as_str() {
                "StringField" => self.values.iter().all(|v| matches!(v, String(_))),
                "IntField" => self.values.iter().all(|v| matches!(v, Integer(_))),
                "FloatField" => self.values.iter().all(|v| numeric(v).is_some()),
                "EnumField" => {
                    self.values.iter().all(|v| matches!(v, String(_)))
                        || self.values.iter().all(|v| matches!(v, Integer(_)))
                }
                _ => false,
            }
    }

    pub fn allows_integer_text(&self, text: &str) -> bool {
        text.parse::<i64>()
            .is_ok_and(|value| self.values.contains(&WriteChoice::Integer(value)))
    }

    pub fn allows_float(&self, value: f64) -> bool {
        self.values.iter().any(|v| numeric(v) == Some(value))
    }

    pub fn correction(&self, value: &str) -> Option<&str> {
        use swlsp_suggestion::{Case, unique_closest_by};
        if value.is_empty() {
            return None;
        }
        let strings = self.values.iter().filter_map(|value| match value {
            WriteChoice::String(text) => Some(text.as_str()),
            _ => None,
        });
        let best = unique_closest_by(value, strings, Case::AsciiInsensitive, 1, |s| s)?;
        (best != value && !best.is_empty()).then_some(best)
    }
}

fn numeric(choice: &WriteChoice) -> Option<f64> {
    match choice {
        WriteChoice::Integer(n) => Some(*n as f64),
        WriteChoice::Float(s) | WriteChoice::String(s) => {
            s.trim_ascii().parse::<f64>().ok().filter(|n| n.is_finite())
        }
        _ => None,
    }
}
