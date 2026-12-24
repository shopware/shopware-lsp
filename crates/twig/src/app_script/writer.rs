//! Track the literal consumed by each writer call, including local aliases.
//! The DAL layer decides which nested hashes really are association rows.
use std::collections::{BTreeMap, btree_map::Entry};

use swlsp_parser_twig::{query, syntax::*};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

use super::{SetIndex, collection_hashes, direct_child, literal_name, method, service_member};
use crate::literal_value::{assigned_value, literal_kind, literal_properties, literal_string};
use crate::{LiteralResolver, LiteralStep};

#[derive(Clone, PartialEq, Eq)]
pub struct WriterTarget {
    pub entity: String,
    pub delete: bool,
    pub path: Vec<LiteralStep>,
}

pub struct WriterRow {
    pub hash: SyntaxNode,
    pub target: WriterTarget,
}

#[derive(Default)]
pub struct WriterPayloads {
    pub rows: Vec<WriterRow>,
    pub literals: LiteralResolver,
    pub invalid: Vec<InvalidWriterInput>,
}

pub struct InvalidWriterInput {
    /// Point at the use, so wrapping a local value does not edit its declaration.
    pub range: TextRange,
    pub target: WriterTarget,
    pub expected: WriterInput,
}

pub enum WriterInput {
    List { single: Option<SyntaxNode> },
    Row,
}

pub fn script_writer_payloads(root: &SyntaxNode, cancelled: impl Fn() -> bool) -> WriterPayloads {
    let mut rows = Rows {
        sets: crate::inference::set_index(root),
        seen: BTreeMap::new(),
        invalid: Vec::new(),
        cancelled: &cancelled,
    };
    for call in query::iterate_nodes(root, &[TWIG_FUNCTION_CALL]) {
        if cancelled() {
            return WriterPayloads::default();
        }
        rows.call(&call);
    }
    WriterPayloads {
        invalid: rows.invalid,
        literals: LiteralResolver(rows.sets),
        rows: rows
            .seen
            .into_values()
            .filter_map(|(hash, target)| {
                Some(WriterRow {
                    hash,
                    target: target?,
                })
            })
            .collect(),
    }
}

struct Rows<'a> {
    sets: SetIndex,
    invalid: Vec<InvalidWriterInput>,
    seen: BTreeMap<TextSize, (SyntaxNode, Option<WriterTarget>)>,
    cancelled: &'a dyn Fn() -> bool,
}

impl Rows<'_> {
    fn call(&mut self, call: &SyntaxNode) -> Option<()> {
        let (receiver, name) = method(call)?;
        if receiver.kind() != TWIG_ACCESSOR
            || literal_name(&service_member(&receiver, &self.sets)?).0 != "writer"
        {
            return None;
        }
        match literal_name(&name).0.as_str() {
            action @ ("upsert" | "delete") => {
                let payload = query::call_argument(call, 1, "payload")?;
                let entity = crate::script_repository::entity_argument(call)
                    .and_then(|literal| literal_string(&literal));
                self.payload(
                    payload,
                    entity.map(|(entity, _)| (entity, action == "delete")),
                    false,
                );
            }
            "sync" => {
                let payload = query::call_argument(call, 0, "payload")?;
                for operation in collection_hashes(&self.sets, payload)? {
                    if (self.cancelled)() {
                        break;
                    }
                    let Some(properties) = literal_properties(&operation) else {
                        continue;
                    };
                    let Some(payload) = properties.get("payload").and_then(|p| p.value.clone())
                    else {
                        continue;
                    };
                    let target = properties.get("entity").and_then(|p| p.string()).and_then(
                        |(entity, _)| {
                            let (action, _) = properties.get("action")?.string()?;
                            match action.as_str() {
                                "delete" => Some((entity, true)),
                                "upsert" => Some((entity, false)),
                                _ => None,
                            }
                        },
                    );
                    self.payload(payload, target, true);
                }
            }
            _ => return None,
        }
        Some(())
    }

    fn payload(&mut self, payload: SyntaxNode, target: Option<(String, bool)>, sync: bool) {
        let Some((_, value)) = assigned_value(&self.sets, payload.clone()) else {
            return;
        };
        let target = target.map(|(entity, delete)| WriterTarget {
            entity,
            delete,
            path: Vec::new(),
        });
        // Only the outer sync batch may use operation names as keys. The
        // payload of each operation has the same list shape as a direct write.
        if value.kind() != TWIG_LITERAL_ARRAY {
            if let Some(target) = target {
                self.non_list(payload, value, target, sync);
            }
            return;
        }
        let Some(items) = direct_child(&value, TWIG_LITERAL_ARRAY_INNER) else {
            return;
        };
        for item in query::list_items(&items).filter(|node| node.kind() == TWIG_EXPRESSION) {
            if (self.cancelled)() {
                break;
            }
            let Some((_, row)) = assigned_value(&self.sets, item.clone()) else {
                continue;
            };
            let invalid = if row.kind() == TWIG_LITERAL_HASH {
                // Keep empty rows available to completion while editing.
                match row_shape(&row) {
                    Some(RowShape::NumericKey) => true,
                    shape => {
                        self.visit(row, target.clone(), 0);
                        matches!(shape, Some(RowShape::Empty))
                    }
                }
            } else {
                literal_kind(&row).is_some()
            };
            if invalid && let Some(target) = &target {
                self.invalid.push(InvalidWriterInput {
                    range: item.range_trimmed_trivia(),
                    target: target.clone(),
                    expected: WriterInput::Row,
                });
            }
        }
    }

    fn non_list(
        &mut self,
        payload: SyntaxNode,
        value: SyntaxNode,
        target: WriterTarget,
        sync: bool,
    ) {
        let single = if value.kind() == TWIG_LITERAL_HASH {
            let Some(keys) = literal_properties(&value) else {
                return;
            };
            // Empty hashes evaluate to [] in PHP. Numeric string keys may
            // also form a PHP list. Leave those cases to the runtime.
            if keys.is_empty() || keys.keys().all(|name| name.parse::<usize>().is_ok()) {
                return;
            }
            Some(value)
        } else {
            // The sync operation inspection owns scalar and empty payloads.
            if sync || literal_kind(&value).is_none() {
                return;
            }
            None
        };
        self.invalid.push(InvalidWriterInput {
            range: payload.range_trimmed_trivia(),
            target,
            expected: WriterInput::List { single },
        });
    }

    fn visit(&mut self, hash: SyntaxNode, mut target: Option<WriterTarget>, depth: usize) {
        if depth > 12 || (self.cancelled)() {
            return;
        }
        // A shared literal is usable only if all consumers agree. Propagate
        // ambiguity to its children once, even for repeated alias chains.
        match self.seen.entry(hash.text_range().start()) {
            Entry::Vacant(entry) => {
                entry.insert((hash.clone(), target.clone()));
            }
            Entry::Occupied(mut entry) => {
                let previous = &mut entry.get_mut().1;
                if previous.is_none() || *previous == target {
                    return;
                }
                *previous = None;
                target = None;
            }
        }
        if target.as_ref().is_some_and(|t| t.delete) {
            return;
        }
        let Some(properties) = literal_properties(&hash) else {
            return;
        };
        for (key, property) in properties {
            let Some((expression, value)) =
                property.value.and_then(|v| assigned_value(&self.sets, v))
            else {
                continue;
            };
            if !matches!(value.kind(), TWIG_LITERAL_HASH | TWIG_LITERAL_ARRAY) {
                continue;
            }
            let nested = target.clone().map(|mut t| {
                t.path.push(LiteralStep::Key(key));
                if value.kind() == TWIG_LITERAL_ARRAY {
                    t.path.push(LiteralStep::Element);
                }
                t
            });
            if value.kind() == TWIG_LITERAL_HASH {
                self.visit(value, nested, depth + 1);
            } else {
                for child in collection_hashes(&self.sets, expression).unwrap_or_default() {
                    self.visit(child, nested.clone(), depth + 1);
                }
            }
        }
    }
}

enum RowShape {
    Empty,
    NumericKey,
    Map,
}

/// PHP converts decimal string keys to integers when the spelling is
/// canonical. A writer row needs at least one key and every key must be a string.
fn row_shape(hash: &SyntaxNode) -> Option<RowShape> {
    hash.child_token_of_kind(TK_CLOSE_CURLY)?;
    let items = direct_child(hash, TWIG_LITERAL_HASH_ITEMS)?;
    let mut shape = RowShape::Empty;
    for pair in query::list_items(&items) {
        let key = direct_child(&pair, TWIG_LITERAL_HASH_KEY)?;
        if direct_child(&key, TWIG_LITERAL_NUMBER).is_some()
            || direct_child(&key, TWIG_LITERAL_STRING)
                .and_then(|literal| literal_string(&literal))
                .is_some_and(|(name, _)| name.parse::<i64>().is_ok_and(|n| n.to_string() == name))
        {
            return Some(RowShape::NumericKey);
        }
        shape = RowShape::Map;
    }
    Some(shape)
}
