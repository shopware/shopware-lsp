//! Extract only the flags on a field's own call chain. A JSON mapping,
//! for example, may contain another field with unrelated flags.
use super::CreateRequirement;
use crate::Field;
use crate::index::short_name;
use std::collections::HashSet;
use swlsp_parser_php::{query, syntax::*};
use swlsp_syntax::SyntaxNode;

#[derive(Default)]
pub(crate) struct FieldFlags {
    pub primary: bool,
    pub runtime: bool,
    pub computed: bool,
    pub deprecated: Option<crate::Deprecation>,
    pub(super) protected: bool,
    pub(super) choice: Option<SyntaxNode>,
    required: bool,
    inherited: bool,
}

impl FieldFlags {
    pub fn read(creation: &SyntaxNode) -> Self {
        let mut flags = Self::default();
        for parent in creation.ancestors().skip(1) {
            match parent.kind() {
                PHP_PARENTHESIZED => continue,
                PHP_MEMBER_CALL => {}
                _ => break,
            }
            match query::call_method_name(&parent).as_str() {
                "setFlags" => flags = Self::default(),
                "addFlags" => {}
                _ => continue,
            }
            for argument in query::arguments(&parent) {
                let Some(flag) = query::direct_child(&argument, PHP_OBJECT_CREATION) else {
                    continue;
                };
                match short_name(&query::object_class_name(&flag)) {
                    "Choice" => flags.choice = Some(flag),
                    "Deprecated" => flags.deprecated = crate::Deprecation::read(&flag),
                    "PrimaryKey" => flags.primary = true,
                    "Runtime" => flags.runtime = true,
                    "Computed" => flags.computed = true,
                    "WriteProtected" => flags.protected = true,
                    "Required" => flags.required = true,
                    "Inherited" => flags.inherited = true,
                    _ => {}
                }
            }
        }
        flags
    }

    pub fn create_requirement(&self, creation: &SyntaxNode, kind: &str) -> CreateRequirement {
        // Unknown serializers may generate their own values. In particular
        // IDs, versions, timestamps and audit fields come from the context.
        if !self.required
            || self.primary
            || self.protected
            || self.runtime
            || self.computed
            || !matches!(
                kind,
                "BoolField"
                    | "IntField"
                    | "FloatField"
                    | "StringField"
                    | "LongTextField"
                    | "JsonField"
                    | "ListField"
                    | "PriceField"
                    | "NumberRangeField"
                    | "FkField"
                    | "DateField"
                    | "DateTimeField"
                    | "EmailField"
                    | "PasswordField"
                    | "TranslationsAssociationField"
                    | "TranslatedField"
            )
            || !known_input(creation, kind)
            || conditional(creation)
        {
            CreateRequirement::Optional
        } else if self.inherited {
            CreateRequirement::ParentOnly
        } else {
            CreateRequirement::Required
        }
    }
}

/// A field added behind a feature flag may be absent or optional at runtime.
fn conditional(creation: &SyntaxNode) -> bool {
    creation
        .ancestors()
        .take_while(|node| node.kind() != PHP_METHOD_DECLARATION)
        .any(|node| {
            matches!(
                node.kind(),
                PHP_IF_STATEMENT
                    | PHP_SWITCH_STATEMENT
                    | PHP_TERNARY_EXPRESSION
                    | PHP_MATCH_EXPRESSION
            )
        })
}

fn known_input(creation: &SyntaxNode, kind: &str) -> bool {
    // Required fields inside a JsonField mapping are not keys of this row.
    if let Some(owner) = creation
        .parent()
        .and_then(|node| query::object_creation_at(&node))
        && short_name(&query::object_class_name(&owner)).ends_with("Field")
    {
        return false;
    }
    // A JsonField can provide a serializer default in the constructor.
    if kind == "JsonField"
        && query::arguments(creation)
            .enumerate()
            .any(|(i, arg)| i == 3 || query::argument_name(&arg) == "default")
    {
        return false;
    }
    if kind == "TranslationsAssociationField" {
        return true;
    }
    let position = usize::from(kind != "TranslatedField");
    query::argument_expression(creation, position).is_some_and(|key| {
        key.kind() == PHP_STRING && !query::string_value(&key).contains(['$', '\\'])
    })
}

/// No override means EntityDefinition's empty map. A dynamic return can
/// supply any key, so no missing input can be established for that case.
#[derive(Default)]
pub(crate) enum CreateDefaults {
    #[default]
    Empty,
    Known(HashSet<String>),
    Unknown,
}

impl CreateDefaults {
    pub fn read(method: &SyntaxNode) -> Self {
        let returns = query::nodes(method, &[PHP_RETURN_STATEMENT]);
        let [statement] = returns.as_slice() else {
            return Self::Unknown;
        };
        let Some(array) = query::direct_child(statement, PHP_ARRAY) else {
            return Self::Unknown;
        };
        let mut keys = HashSet::new();
        for item in query::array_items(&array) {
            let Some(key) = query::array_item_key(&item).filter(|k| k.kind() == PHP_STRING) else {
                return Self::Unknown;
            };
            let name = query::string_value(&key);
            if name.is_empty() || name.contains(['$', '\\']) {
                return Self::Unknown;
            }
            keys.insert(name);
        }
        Self::Known(keys)
    }

    fn supplies(&self, field: &Field) -> bool {
        match self {
            Self::Empty => false,
            Self::Unknown => true,
            Self::Known(keys) => keys.contains(&field.name),
        }
    }

    pub fn apply(&self, child: &Self, fields: &mut [Field]) {
        for field in fields {
            if field.create == CreateRequirement::Optional {
                continue;
            }
            field.create = match (
                field.create.applies(false) && !self.supplies(field),
                field.create.applies(true) && !child.supplies(field),
            ) {
                (true, true) => CreateRequirement::Required,
                (true, false) => CreateRequirement::ParentOnly,
                (false, true) => CreateRequirement::ChildOnly,
                (false, false) => CreateRequirement::Optional,
            };
        }
    }
}
