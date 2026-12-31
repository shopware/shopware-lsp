//! What Admin API routes answer, from the PHP controllers.
//!
//! JavaScript services say which route they request, not what comes back:
//! the type of `userService.getUser()` is then
//! `Promise<AdminApiResponse<"get", "/api/_info/me">>`. The controller of the
//! route stands in for the type nobody wrote.

use std::sync::{Arc, OnceLock};

use crate::*;

/// The body a route answers with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApiResponseBody {
    /// As a TypeScript type; empty when the PHP code does not tell.
    pub type_: String,
    /// JSON:API documents only have this type once
    /// `ApiService.handleResponse()` has read them.
    pub json_api: bool,
    /// The controller.
    pub file_path: String,
}

/// Looks up responses without a dependency on the PHP indexes.
pub trait ApiResponses: Send + Sync {
    /// Advanced whenever another controller may answer a route.
    fn revision(&self) -> u64;
    /// What a `verb` request to `path` (`/api/…`, with
    /// [`API_PATH_WILDCARD`] for what is only known at runtime) answers.
    fn response(&self, verb: &str, path: &str) -> IndexResult<Option<ApiResponseBody>>;
}

#[derive(Default)]
pub(crate) struct ApiResponseSource(OnceLock<Arc<dyn ApiResponses>>);

impl AdminComponentIndexer {
    /// Reads the responses of Admin API routes from `responses`.
    pub fn set_api_responses(&self, responses: Arc<dyn ApiResponses>) {
        if self.api_responses.0.set(responses).is_ok() {
            self.invalidate_template_component_cache();
        }
    }

    pub(crate) fn api_responses_revision(&self) -> u64 {
        let responses = self.api_responses.0.get();
        responses.map_or(0, |responses| responses.revision())
    }

    /// `type_` with every response replaced by what its route answers.
    pub(crate) fn with_api_responses(&self, type_: &str) -> IndexResult<ExpandedType> {
        let mut context_path = String::new();
        let type_ = replace_api_responses(type_, |verb, path, handled| {
            let Some(responses) = self.api_responses.0.get() else {
                return Ok(String::new());
            };
            let body = responses.response(verb, path)?.unwrap_or_default();
            if body.type_.is_empty() || body.json_api && !handled {
                return Ok(String::new());
            }
            context_path = body.file_path;
            Ok(body.type_)
        })?;
        Ok(ExpandedType {
            type_,
            context_path,
        })
    }

    pub(crate) fn follow_api_responses(
        &self,
        resolved: &mut ResolvedVueExpressionType,
    ) -> IndexResult<()> {
        if resolved.type_.contains(API_RESPONSE_TYPE) {
            let expanded = self.with_api_responses(&resolved.type_)?;
            resolved.type_ = expanded.type_;
            if !expanded.context_path.is_empty() {
                resolved.context_path = expanded.context_path;
            }
        }
        Ok(())
    }
}

/// A type without [`API_RESPONSE_TYPE`].
pub(crate) struct ExpandedType {
    pub type_: String,
    /// The controller the last response is from; empty without one.
    pub context_path: String,
}

/// `type_` with every response as `unknown`.
pub(crate) fn without_api_responses(type_: &str) -> String {
    replace_api_responses(type_, |_, _, _| Ok(String::new())).unwrap_or_default()
}

fn replace_api_responses(
    type_: &str,
    mut response: impl FnMut(&str, &str, bool) -> IndexResult<String>,
) -> IndexResult<String> {
    let opening = format!("{API_RESPONSE_TYPE}<");
    let mut result = String::new();
    let mut rest = type_;
    while let Some(start) = rest.find(&opening) {
        let Some(length) = rest[start..].find('>') else {
            break;
        };
        let arguments =
            split_admin_type_top_level(&rest[start + opening.len()..start + length], b',');
        let body = match api_response_type_request(&arguments) {
            Some((verb, path, handled)) => response(&verb, &path, handled)?,
            None => String::new(),
        };
        result.push_str(&rest[..start]);
        result.push_str(if body.is_empty() { "unknown" } else { &body });
        rest = &rest[start + length + 1..];
    }
    result.push_str(rest);
    Ok(result)
}
