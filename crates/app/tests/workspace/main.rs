//! Workspace integration tests for `swlsp-app`.

pub use swlsp_app::{
    DOMAINS, Workspace, ensure_parsers_linked, project_cache_folder_in, workspace_factory_in,
};

mod precedence {
    pub use swlsp_app::PRECEDENCE;
}

mod tests {
    mod support;

    mod admin_api_responses_test;
    mod admin_entity_fields_test;
    mod admin_service_types_test;
    mod admin_store_fields_test;
    mod client_profile_test;
    mod diagnostics_refresh_test;
    mod doctrine_dbal_test;
    mod extension_points_test;
    mod fix_all_test;
    mod inspection_inputs_test;
    mod inspection_reference_test;
    mod php_editor_test;
    mod php_extract_method_test;
    mod php_extract_variable_test;
    mod php_imports_test;
    mod php_suppression_test;
    mod phpunit_navigation;
    mod providers_context_test;
    mod providers_document_lifecycle_test;
    mod providers_store_compliance_test;
    mod run_order_test;
    mod smoke_test;
    mod twig_app_script_test;
    mod twig_cms_config_test;
    mod twig_include_completion_test;
    mod twig_locals_test;
    mod twig_types_action_test;
    mod workspace_asset_snapshot_test;
    mod workspace_diagnostics_test;
    mod workspace_test;
}
