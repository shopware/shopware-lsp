//! Equality filters, including the shorthand map and pipe-delimited values
//! accepted by Shopware's QueryStringParser.
use super::shape::Object;
use crate::dal_criteria::{
    check::{PathCheck, check_path},
    choices::{Checks, ChoiceIssue, Filter},
};
use std::collections::BTreeMap;
use swlsp_lsp::Context;
use swlsp_shopware_dal::{Definition, FieldPath};
use swlsp_syntax::{TextRange, TextSize};
use swlsp_twig::{LiteralProperty, LiteralValue};

fn equality(properties: &BTreeMap<String, LiteralProperty>) -> Option<(String, TextRange, bool)> {
    let (kind, _) = properties.get("type")?.string()?;
    let many = match kind.as_str() {
        "equals" => false,
        "equalsAny" | "equalsAll" => true,
        _ => return None,
    };
    let (name, range) = properties.get("field")?.string()?;
    Some((name, range, many))
}

impl super::ScriptCriteria {
    /// Preserve the existing hook, alias and nested association resolution
    /// when the edited value itself is still incomplete.
    pub(crate) fn with_filter<T>(
        &self,
        ctx: &Context,
        syntax: &swlsp_lsp::SyntaxContext,
        pos: &swlsp_twig::HashValueCompletion,
        visit: impl FnOnce(&Definition, &swlsp_shopware_dal::Field, bool) -> Option<T>,
    ) -> Option<T> {
        let (expression, path) = pos.hash_path()?;
        let (associations, steps) = super::association_scope(&path);
        let kind = super::shape::object(steps, &pos.hash)?;
        let properties = pos.known_properties()?;
        let (name, range, many) = match kind {
            Object::SimpleFilter => (pos.name.clone(), pos.key_range, false),
            Object::Filter if pos.name == "value" => equality(&properties)?,
            _ => return None,
        };
        if pos.array_item && !many {
            return None;
        }
        let entity = self.criteria_entity(ctx, syntax, &expression)?;
        let snapshot = self.catalog.snapshot(ctx)?;
        let owner = super::scoped_definition(&snapshot.definitions, &entity, &associations)?;
        let path = FieldPath {
            value: &name,
            start: range.start(),
        };
        let PathCheck::Scalar(def, field) =
            check_path(&snapshot.definitions, owner, path, true, false)?
        else {
            return None;
        };
        visit(def, field, many)
    }
}

pub(super) struct Filters<'a, 'd> {
    pub ctx: &'a Context,
    pub source: &'a str,
    pub definitions: &'d [Definition],
    pub checks: &'a mut Checks<'d>,
    pub issues: &'a mut Vec<ChoiceIssue>,
}

impl<'d> Filters<'_, 'd> {
    pub fn check(
        &mut self,
        owner: &'d Definition,
        kind: Object,
        properties: &BTreeMap<String, LiteralProperty>,
    ) {
        match kind {
            Object::SimpleFilter => {
                for (name, property) in properties {
                    if self.ctx.is_cancelled() {
                        return;
                    }
                    self.field(
                        owner,
                        FieldPath {
                            value: name,
                            start: property.key_range.start(),
                        },
                        property,
                        false,
                    );
                }
            }
            Object::Filter => {
                if let Some((name, range, many)) = equality(properties)
                    && let Some(value) = properties.get("value")
                {
                    self.field(
                        owner,
                        FieldPath {
                            value: &name,
                            start: range.start(),
                        },
                        value,
                        many,
                    );
                }
            }
            _ => {}
        }
    }

    fn field(
        &mut self,
        owner: &'d Definition,
        path: FieldPath<'_>,
        property: &LiteralProperty,
        many: bool,
    ) {
        let Some(PathCheck::Scalar(definition, field)) =
            check_path(self.definitions, owner, path, true, false)
        else {
            return;
        };
        let Some(filter) = self.checks.filter(self.ctx, definition, field) else {
            return;
        };
        let Some((value, range)) = property.literal() else {
            return;
        };
        if many {
            match &value {
                LiteralValue::Array { .. } | LiteralValue::Hash { .. } => {
                    property.visit_literal_items(
                        || self.ctx.is_cancelled(),
                        |value, range| {
                            scalar(&filter, self.source, value, range, self.issues);
                        },
                    );
                    return;
                }
                LiteralValue::String(text) if text.contains('|') => {
                    if text.contains('\\') {
                        return;
                    }
                    let mut start = range.start() + TextSize::from(1);
                    for part in text.split('|').take_while(|_| !self.ctx.is_cancelled()) {
                        let span = TextRange::at(start, TextSize::of(part));
                        if !matches!(part, "" | "0")
                            && let Some(mut issue) = filter.check(part, span, true)
                        {
                            // A split substring is not a stand-alone quoted literal.
                            issue.replacement = None;
                            self.issues.push(issue);
                        }
                        start = span.end() + TextSize::from(1);
                    }
                    return;
                }
                LiteralValue::String(text) if text == "0" => return,
                _ => {}
            }
        }
        scalar(&filter, self.source, value, range, self.issues);
    }
}

fn scalar(
    filter: &Filter<'_>,
    source: &str,
    value: LiteralValue,
    range: TextRange,
    issues: &mut Vec<ChoiceIssue>,
) {
    let issue = match value {
        LiteralValue::String(s) => filter.check(&s, range, true),
        LiteralValue::Number { .. } => source
            .get(usize::from(range.start())..usize::from(range.end()))
            .and_then(|n| filter.check(n, range, false)),
        _ => None,
    };
    if let Some(issue) = issue {
        issues.push(issue);
    }
}
