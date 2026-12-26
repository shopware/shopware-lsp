//! Shopware Administration diagnostics.

mod analyzer;
mod api_route;
mod block_override;
mod code_quality;
mod component_loading;
mod components;
mod i18n_deprecation;
mod privilege;
mod registry;
mod route_privilege;
mod slot_migration;
mod super_call;
mod twig;
mod twig_migration;

#[cfg(test)]
mod test_fixture;
#[cfg(test)]
mod tests_analyzer_a;
#[cfg(test)]
mod tests_analyzer_b;
#[cfg(test)]
mod tests_analyzer_c;
#[cfg(test)]
mod tests_api_route;
#[cfg(test)]
mod tests_code_quality;
#[cfg(test)]
mod tests_misc;
#[cfg(test)]
mod tests_super_call;

pub use analyzer::AdminAnalyzer;
pub use api_route::{ADMIN_API_ROUTE_CODES, AdminApiRouteAnalyzer};
pub(crate) use api_route::{action_routes, answering_routes};
pub use block_override::{
    ADMIN_BLOCK_OVERRIDE_CONDITIONAL_CODE, ADMIN_BLOCK_OVERRIDE_NESTED_CODE,
    ADMIN_BLOCK_OVERRIDE_REPEATED_CODE, ADMIN_BLOCK_PARENT_CONDITIONAL_CODE,
    ADMIN_BLOCK_PARENT_REPEATED_CODE, AdminBlockOverrideAnalyzer,
};
pub use code_quality::{
    ADMIN_CODE_QUALITY_CODES, ADMIN_INLINE_LIFECYCLE_CODE, ADMIN_LEGACY_HOOK_CODE,
    ADMIN_STATE_DEPRECATED_CODE, ADMIN_UNDECLARED_EMIT_CODE, AdminCodeQualityAnalyzer,
};
pub(crate) use code_quality::{component_object, line_indent};
pub use component_loading::{
    ADMIN_SYNC_REGISTRATION_CODE, AdminComponentLoadingAnalyzer, HEAVY_COMPONENT_BYTES,
};
pub(crate) use component_loading::{SyncRegistration, count_mentions};
pub use i18n_deprecation::AdminI18nDeprecationAnalyzer;
pub(crate) use route_privilege::RoutePrivilege;
pub use slot_migration::AdminSlotMigrationAnalyzer;
pub use twig_migration::{AdminTwigMigrationAnalyzer, AdminTwigMigrationPayload};

use serde_json::{Map, Value};

/// A JSON string list (`[]` when empty).
pub(crate) fn string_array(values: Vec<String>) -> Value {
    Value::Array(values.into_iter().map(Value::String).collect())
}

/// Builds a payload object from `(key, value)` pairs.
pub(crate) fn payload(entries: Vec<(&str, Value)>) -> Value {
    let mut map = Map::new();
    for (key, value) in entries {
        map.insert(key.to_owned(), value);
    }
    Value::Object(map)
}

pub(crate) fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}
