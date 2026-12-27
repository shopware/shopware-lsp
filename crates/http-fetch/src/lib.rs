//! Blocking HTTPS fetcher for historical Shopware Storefront templates from
//! GitHub when local git history is unavailable.
//!
//! Kept in its own leaf crate so `swlsp-ide-twig` and the rest of the analysis
//! crates stay offline and free of the HTTP/TLS dependency tree.

use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
enum FetchError {
    #[error("configure TLS")]
    Tls(#[source] rustls::Error),
    #[error("create HTTP client")]
    Client(#[source] reqwest::Error),
    #[error("failed to fetch from GitHub")]
    Request(#[source] reqwest::Error),
    #[error("GitHub returned status {status} for version {version}")]
    Status { status: u16, version: String },
    #[error("failed to read GitHub response")]
    Body(#[source] reqwest::Error),
}

/// Fetches a Storefront file at `version` from the Shopware GitHub repository.
pub fn fetch_storefront_file(relative: &str, version: &str) -> Result<String, String> {
    github_content(relative, version).map_err(|error| error_chain(&error))
}

fn github_content(relative: &str, version: &str) -> Result<String, FetchError> {
    let url = format!(
        "https://raw.githubusercontent.com/shopware/shopware/{version}/src/Storefront/{relative}"
    );
    let client = http_client()?;
    let response = client.get(&url).send().map_err(FetchError::Request)?;
    let status = response.status();
    if status != reqwest::StatusCode::OK {
        return Err(FetchError::Status {
            status: status.as_u16(),
            version: version.to_owned(),
        });
    }
    response.text().map_err(FetchError::Body)
}

/// A blocking client with a 30 second timeout that trusts the bundled
/// Mozilla roots. Must not be built or dropped on an async task.
fn http_client() -> Result<reqwest::blocking::Client, FetchError> {
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(FetchError::Tls)?
    .with_root_certificates(roots)
    .with_no_client_auth();
    reqwest::blocking::Client::builder()
        .use_preconfigured_tls(tls)
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(FetchError::Client)
}

fn error_chain(error: &dyn std::error::Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    message
}

#[cfg(test)]
mod tests {
    use super::github_content;

    /// Needs network access: `cargo test -p swlsp-http-fetch -- --ignored`.
    #[test]
    #[ignore = "fetches from raw.githubusercontent.com"]
    fn github_content_fetches_storefront_templates_and_reports_missing_versions() {
        let content = github_content("Resources/views/storefront/base.html.twig", "v6.6.10.0")
            .expect("fetch base.html.twig");
        assert!(
            content.contains("{% block base_doctype %}"),
            "{content:.200}"
        );
        let error = github_content(
            "Resources/views/storefront/base.html.twig",
            "v0.0.0-missing",
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "GitHub returned status 404 for version v0.0.0-missing"
        );
    }
}
