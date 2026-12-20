//! Centralizes the PHP version required by syntax understood by the
//! permissive PHP parser.

mod detect;

pub use detect::{Occurrence, detect, detect_unsupported};

use swlsp_php_project::Version;

/// The first PHP release supporting a feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Definition {
    pub feature: Feature,
    pub name: &'static str,
    pub major: i64,
    pub minor: i64,
}

// Keep each feature's stable ID, diagnostic name and first release together.
macro_rules! features {
    ($($variant:ident, $id:literal, $name:literal, $major:literal, $minor:literal;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Feature { $($variant,)* }

        impl Feature {
            pub const ALL: [Self; [$(stringify!($variant)),*].len()] = [$(Self::$variant,)*];

            pub fn id(self) -> &'static str {
                match self { $(Self::$variant => $id,)* }
            }

            pub fn from_id(id: &str) -> Option<Self> {
                match id { $($id => Some(Self::$variant),)* _ => None }
            }
        }

        pub const fn lookup(feature: Feature) -> Definition {
            match feature {
                $(Feature::$variant => Definition { feature, name: $name, major: $major, minor: $minor },)*
            }
        }
    };
}

features! {
    IndentedHeredoc, "indented-heredoc", "Indented heredoc terminators", 7, 3;
    ListReferences, "list-references", "References in list assignments", 7, 3;
    TrailingCallComma, "trailing-call-comma", "Trailing commas in calls", 7, 3;
    TypedProperties, "typed-properties", "Typed properties", 7, 4;
    ArrowFunctions, "arrow-functions", "Arrow functions", 7, 4;
    CoalesceAssignment, "coalesce-assignment", "Null coalescing assignments", 7, 4;
    ArrayUnpacking, "array-unpacking", "Unpacking in array literals", 7, 4;
    NumericSeparators, "numeric-separators", "Numeric literal separators", 7, 4;
    Attributes, "attributes", "Attributes", 8, 0;
    NamedArguments, "named-arguments", "Named arguments", 8, 0;
    MatchExpressions, "match-expressions", "Match expressions", 8, 0;
    NullsafeOperator, "nullsafe-operator", "The nullsafe operator", 8, 0;
    PropertyPromotion, "property-promotion", "Constructor property promotion", 8, 0;
    ThrowExpressions, "throw-expressions", "Throw expressions", 8, 0;
    UnionTypes, "union-types", "Union types", 8, 0;
    MixedType, "mixed-type", "The mixed type", 8, 0;
    StaticReturn, "static-return", "The static return type", 8, 0;
    NonCapturingCatch, "non-capturing-catch", "Catch clauses without a variable", 8, 0;
    TrailingParameterComma, "trailing-parameter-comma", "Trailing commas in parameter lists", 8, 0;
    Enums, "enums", "Enums", 8, 1;
    IntersectionTypes, "intersection-types", "Intersection types", 8, 1;
    ReadonlyProperties, "readonly-properties", "Readonly properties", 8, 1;
    NeverType, "never-type", "The never type", 8, 1;
    FirstClassCallables, "first-class-callables", "First-class callables", 8, 1;
    NewInInitializers, "new-in-initializers", "New expressions in initializers", 8, 1;
    FinalConstants, "final-constants", "Final class constants", 8, 1;
    ExplicitOctal, "explicit-octal", "Explicit octal literals", 8, 1;
    DnfTypes, "dnf-types", "Disjunctive normal form types", 8, 2;
    ReadonlyClasses, "readonly-classes", "Readonly classes", 8, 2;
    TrueType, "true-type", "The true type", 8, 2;
    StandaloneFalse, "standalone-false", "Standalone false types", 8, 2;
    StandaloneNull, "standalone-null", "Standalone null types", 8, 2;
    TraitConstants, "trait-constants", "Trait constants", 8, 2;
    TypedClassConstants, "typed-class-constants", "Typed class constants", 8, 3;
    ReadonlyAnonymous, "readonly-anonymous", "Readonly anonymous classes", 8, 3;
    DynamicStaticInitializers, "dynamic-static-initializers", "Non-constant static variable initializers", 8, 3;
    DynamicConstants, "dynamic-constants", "Dynamic class constant fetches", 8, 3;
    AsymmetricVisibility, "asymmetric-visibility", "Asymmetric property visibility", 8, 4;
    PropertyHooks, "property-hooks", "Property hooks", 8, 4;
    NewDereference, "new-dereference", "Dereferencing new without parentheses", 8, 4;
    FinalProperties, "final-properties", "Final properties", 8, 4;
    ExitCallable, "exit-callable", "First-class exit and die callables", 8, 4;
    ConstantCallable, "constant-callable", "First-class callables in constant expressions", 8, 5;
    StaticAsymmetricVisibility, "static-asymmetric-visibility", "Asymmetric visibility on static properties", 8, 5;
    CloneCallable, "clone-callable", "First-class clone callables", 8, 5;
    OverrideProperty, "override-property", "Override attributes on properties", 8, 5;
    VoidCast, "void-cast", "Casts to void", 8, 5;
    ConstantAttributes, "constant-attributes", "Attributes on global constants", 8, 5;
    PipeOperator, "pipe-operator", "The pipe operator", 8, 5;
    CloneWith, "clone-with", "Cloning with modified properties", 8, 5;
    FinalPromotion, "final-promotion", "Final promoted properties", 8, 5;
    ConstantObjectWrite, "constant-object-write", "Property writes on constant objects", 8, 6;
    OverrideConstant, "override-constant", "Override attributes on class constants and enum cases", 8, 6;
    PartialApplication, "partial-application", "Partial function application", 8, 6;
    ReadonlyDefaults, "readonly-defaults", "Readonly property defaults", 8, 6;
}

/// Highest PHP release gated by any registered [`Feature`].
pub const fn max_feature_version() -> Version {
    let mut major = 0;
    let mut minor = 0;
    let mut index = 0;
    while index < Feature::ALL.len() {
        let definition = lookup(Feature::ALL[index]);
        if definition.major > major || (definition.major == major && definition.minor > minor) {
            major = definition.major;
            minor = definition.minor;
        }
        index += 1;
    }
    Version::new(major, minor, 0)
}

/// Whether `version` supports `feature`.
pub fn supports(version: Version, feature: Feature) -> bool {
    let definition = lookup(feature);
    version.at_least(definition.major, definition.minor)
}

/// Whether `version` supports the feature with string ID `id`. Unknown IDs
/// are deliberately unsupported so a new feature cannot silently leak into
/// older projects without a registry entry.
pub fn supports_id(version: Version, id: &str) -> bool {
    Feature::from_id(id).is_some_and(|feature| supports(version, feature))
}

/// Registry definitions in deterministic version/ID order.
pub fn all() -> Vec<Definition> {
    let mut result: Vec<Definition> = Feature::ALL.into_iter().map(lookup).collect();
    result.sort_by(|left, right| {
        (left.major, left.minor, left.feature.id()).cmp(&(
            right.major,
            right.minor,
            right.feature.id(),
        ))
    });
    result
}

/// The user-facing version diagnostic.
pub fn unsupported_message(definition: &Definition, configured: Version) -> String {
    format!(
        "{} (PHP {}.{} or newer) cannot be used with the package minimum of PHP {}.{}",
        definition.name, definition.major, definition.minor, configured.major, configured.minor
    )
}

#[cfg(test)]
mod tests;
