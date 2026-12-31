//! The `Deprecated` flag of a field: Shopware removes the field in a later
//! version and may name the one that takes its place.
use serde::{Deserialize, Serialize};
use swlsp_parser_php::query;
use swlsp_syntax::SyntaxNode;

use crate::{Definition, Field};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Deprecation {
    /// As written in the definition: `v6.7.13.0`.
    pub since: String,
    pub removed_in: String,
    /// Empty without a replacement. Can be a path into a JSON field.
    pub replaced_by: String,
}

impl Deprecation {
    /// Reads `new Deprecated('v6.7.13.0', 'v6.8.0.0', 'replacement')`.
    pub(crate) fn read(flag: &SyntaxNode) -> Option<Self> {
        let argument = |index: usize, name: &str| {
            query::arguments(flag)
                .enumerate()
                .find(|(position, argument)| {
                    let given = query::argument_name(argument);
                    given == name || given.is_empty() && *position == index
                })
                .and_then(|(_, argument)| {
                    query::direct_child(&argument, swlsp_parser_php::syntax::PHP_STRING)
                })
                .map_or_else(String::new, |value| query::string_value(&value))
        };
        let result = Self {
            since: argument(0, "deprecatedSince"),
            removed_in: argument(1, "willBeRemovedIn"),
            replaced_by: argument(2, "replacedBy"),
        };
        (!result.since.is_empty() && !result.removed_in.is_empty()).then_some(result)
    }

    /// The numbers of the version that introduced the deprecation, and with
    /// it the replacement.
    pub fn since_version(&self) -> Option<(i64, i64, i64)> {
        let mut parts = self.since.trim_start_matches('v').split('.');
        let mut next = || parts.next()?.parse().ok();
        Some((next()?, next()?, next()?))
    }

    pub fn since_label(&self) -> &str {
        version_label(&self.since)
    }

    pub fn removed_in_label(&self) -> &str {
        version_label(&self.removed_in)
    }
}

/// `v6.8.0.0` as people write it: `6.8`.
fn version_label(version: &str) -> &str {
    let mut label = version.trim_start_matches('v');
    while label.matches('.').count() > 1
        && let Some(shorter) = label.strip_suffix(".0")
    {
        label = shorter;
    }
    label
}

impl Definition {
    /// The replacement of a deprecated value field, when it holds the same
    /// kind of value. The product's `states` became `type`, for example, but
    /// a list of strings cannot be renamed to a string.
    pub fn equivalent_replacement(&self, field: &Field) -> Option<&Field> {
        let name = &field.deprecated.as_ref()?.replaced_by;
        self.fields.iter().find(|other| {
            other.name == *name
                && !field.association
                && !other.association
                && other.type_ == field.type_
                && other.deprecated.is_none()
        })
    }
}
