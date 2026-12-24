//! Shared finite field constraints for writes and equality filters.
use super::options::{OptionResolver, ResolvedOptions};
use std::collections::HashMap;
use swlsp_lsp::Context;
use swlsp_shopware_dal::{Definition, Field, WriteChoice, WriteOptions};
use swlsp_syntax::TextRange;

/// Several filters or payload rows may use the same field. Resolve each set
/// once per analysis, including the live PHP overlay.
pub(crate) struct Checks<'a> {
    resolver: &'a OptionResolver,
    sets: HashMap<&'a WriteOptions, ResolvedOptions>,
}

impl<'a> Checks<'a> {
    pub fn new(resolver: &'a OptionResolver) -> Self {
        Self {
            resolver,
            sets: HashMap::new(),
        }
    }

    pub fn allowed(&mut self, ctx: &Context, field: &'a Field) -> Option<&ResolvedOptions> {
        let options = field.write_options.as_deref()?;
        if matches!(options, WriteOptions::Choices { strict: false, .. }) {
            return None;
        }
        let set = self
            .sets
            .entry(options)
            .or_insert_with(|| self.resolver.resolve(ctx, options));
        set.validates(field).then_some(set)
    }
}

pub(crate) struct ChoiceIssue {
    pub entity: String,
    pub field: String,
    pub range: TextRange,
    pub expected: Vec<String>,
    pub truncated: bool,
    pub replacement: Option<String>,
}

impl ChoiceIssue {
    pub fn new(
        definition: &Definition,
        field: &Field,
        set: &ResolvedOptions,
        range: TextRange,
        text: Option<&str>,
    ) -> Self {
        let names: Vec<_> = set
            .values
            .iter()
            .take(10)
            .filter_map(|value| match value {
                WriteChoice::String(s) => Some(format!("'{s}'")),
                WriteChoice::Integer(n) => Some(n.to_string()),
                WriteChoice::Float(s) => Some(s.clone()),
                WriteChoice::Constant { .. } => None,
            })
            .collect();
        Self {
            entity: definition.name.clone(),
            field: field.name.clone(),
            range,
            truncated: set.values.len() > names.len(),
            expected: names,
            replacement: text.and_then(|s| set.correction(s)).map(str::to_owned),
        }
    }
}

/// Query values often arrive as strings (including values from the request
/// parser). Compare numeric choices by value, without enforcing write types.
pub(crate) struct Filter<'a> {
    owner: &'a Definition,
    field: &'a Field,
    set: &'a ResolvedOptions,
}

impl<'d> Checks<'d> {
    pub fn filter(
        &mut self,
        ctx: &Context,
        owner: &'d Definition,
        field: &'d Field,
    ) -> Option<Filter<'_>> {
        Some(Filter {
            owner,
            field,
            set: self.allowed(ctx, field)?,
        })
    }
}

impl Filter<'_> {
    pub fn check(&self, text: &str, range: TextRange, quoted: bool) -> Option<ChoiceIssue> {
        if text.is_empty() || text.contains(['\\', '\n', '\r']) {
            return None;
        }
        let valid = match self.set.values.first()? {
            WriteChoice::String(_) if self.field.type_ != "FloatField" => {
                if !quoted {
                    return None;
                }
                self.set
                    .values
                    .iter()
                    .any(|v| matches!(v, WriteChoice::String(name) if name == text))
            }
            WriteChoice::Integer(_) if self.field.type_ != "FloatField" => {
                let value = text.trim_ascii();
                if let Ok(n) = value.parse::<i64>() {
                    self.set.values.contains(&WriteChoice::Integer(n))
                } else {
                    value
                        .parse()
                        .is_ok_and(|value| self.set.allows_float(value))
                }
            }
            _ => text
                .trim_ascii()
                .parse()
                .is_ok_and(|value| self.set.allows_float(value)),
        };
        (!valid).then(|| {
            ChoiceIssue::new(
                self.owner,
                self.field,
                self.set,
                range,
                (quoted && self.field.type_ != "FloatField").then_some(text),
            )
        })
    }
}
