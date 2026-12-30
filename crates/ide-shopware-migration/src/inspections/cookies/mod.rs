//! The `shopware.migration.cookie_provider` inspection and its fix.

mod services;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use serde_json::Value;
use swlsp_ide_php_support::inspections::FixContextPhpExt as _;
use swlsp_lsp::{BoxError, Context, FixContext, FixPresentation, Inspection, bind_fix};
use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::PHP_CLASS_DECLARATION;
use swlsp_php::NameResolver;
use swlsp_rewrite::{DocumentPlan, WorkspacePlan};
use swlsp_shopware::SupportedVersions;
use swlsp_symfony::ServiceIndex;
use swlsp_textutil::eq_ignore_case;
use swlsp_uriutil::file_uri;

use crate::diagnostics::{
    COOKIE_PROVIDER_INTERFACE, CookieProviderAnalyzer, CookieProviderPayload, DeclaredAnalyzer,
    Provider, qualified_class_name, rewrite_provider,
};
use crate::inspections::inspection::BoundInspection;
use crate::inspections::{SimpleRewriteFix, simple_fix};

pub const COOKIE_PROVIDER_FIX_ID: &str = "shopware-cookie-provider-to-listener";

pub fn new_cookie_provider(
    services: Arc<ServiceIndex>,
    versions: impl Into<SupportedVersions>,
) -> Arc<dyn Inspection> {
    Arc::new(BoundInspection {
        definition: CookieProviderAnalyzer::definition(),
        analyzers: vec![Arc::new(CookieProviderAnalyzer::new(services, versions))],
        fixes: vec![simple_fix(CookieProviderFix)],
        bind: Some(Arc::new(|_, payload| {
            if payload.get("convertible") != Some(&Value::Bool(true)) {
                return Vec::new();
            }
            vec![bind_fix(
                COOKIE_PROVIDER_FIX_ID,
                Value::Object(payload.clone()),
            )]
        })),
    })
}

struct CookieProviderFix;

impl SimpleRewriteFix for CookieProviderFix {
    type Payload = CookieProviderPayload;

    fn id(&self) -> &'static str {
        COOKIE_PROVIDER_FIX_ID
    }

    fn present(
        &self,
        _: &Context,
        _: &FixContext,
        payload: &CookieProviderPayload,
    ) -> Result<Option<FixPresentation>, BoxError> {
        if !payload.convertible {
            return Ok(None);
        }
        let title = if payload.raises_version {
            "Shopware: Convert to a CookieGroupCollectEvent listener (requires Shopware 6.7.3)"
        } else {
            "Shopware: Convert to a CookieGroupCollectEvent listener"
        };
        // It removes getCookieGroups(), so it is never applied in bulk.
        Ok(Some(
            FixPresentation::quick_fix(title).preferred(false).lazy(),
        ))
    }

    fn supports_fix_all(&self) -> bool {
        false
    }

    fn build(
        &self,
        ctx: &Context,
        fix: &FixContext,
        payload: CookieProviderPayload,
    ) -> Result<WorkspacePlan, BoxError> {
        let class = fix.resolve_ancestor(PHP_CLASS_DECLARATION)?;
        let (mut editor, root) = fix.php_editor()?;
        let resolver = NameResolver::new(&root);
        let provider = Provider::read(&class, &resolver)
            .ok_or("the cookie provider can no longer be converted")?;
        let interface = phpquery::class_implements(&class)
            .into_iter()
            .find(|name| {
                eq_ignore_case(
                    resolver.resolve(name).trim_matches('\\'),
                    COOKIE_PROVIDER_INTERFACE,
                )
            })
            .ok_or("the class is no longer a cookie provider")?;
        rewrite_provider(&mut editor, &provider, fix.source(), &interface)?;
        let mut plan = fix.finish_php_editor(&editor, true)?;

        let class_name = qualified_class_name(&root, &class);
        for path in &payload.service_files {
            let uri = file_uri(path);
            let snapshot = fix.documents.resolve_document(ctx, &uri)?;
            let edits = services::rewrite_services(
                path,
                &snapshot.document,
                &class_name,
                provider.parameter,
            )?;
            plan.documents.push(DocumentPlan::new(
                snapshot.document.uri.clone(),
                snapshot.version,
                snapshot.document.source_arc().clone(),
                edits,
            ));
        }
        Ok(plan)
    }
}
