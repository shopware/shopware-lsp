//! Requests Administration code sends to the Admin API.
//!
//! `this.httpClient.post('/_action/swag/run')` requests `/api/_action/swag/run`.
//! The path is followed through a local constant, a template string and the
//! `getApiBasePath()` of an `ApiService`. Only paths below a segment
//! starting with `_` count as actions: the generic entity endpoints
//! (`/api/product`, `/api/search/order`) answer every entity and are
//! generated, not declared.

use swlsp_parser_js::query as jsquery;
use swlsp_parser_js::syntax::{
    JS_ARGUMENT, JS_ARROW_FUNCTION, JS_FUNCTION, JS_IDENTIFIER, JS_MEMBER_EXPRESSION, JS_METHOD,
    JS_STRING, JS_VARIABLE_DECLARATION, TK_KEYWORD,
};
use swlsp_syntax::SyntaxNode;

const VERBS: &[&str] = &["get", "post", "patch", "put", "delete"];
/// A part of a path that is only known at runtime.
pub const API_PATH_WILDCARD: &str = "\u{0}";
const WILDCARD: &str = API_PATH_WILDCARD;

/// A request `httpClient` sends to a declared Admin API action route.
pub struct ApiRequest {
    /// `get`, `post`, …
    pub verb: String,
    /// `/api/…`, with [`API_PATH_WILDCARD`] for what is only known at runtime.
    pub path: String,
    /// The argument that gives the path.
    pub argument: SyntaxNode,
}

/// The request of an `httpClient.<verb>(path, …)` call; `None` for any
/// other call, a path that cannot be told and a generic entity endpoint.
pub fn api_request(call: &SyntaxNode) -> Option<ApiRequest> {
    any_api_request(call).filter(|request| is_api_action_path(&request.path))
}

/// As [`api_request`], for every path that can be told.
fn any_api_request(call: &SyntaxNode) -> Option<ApiRequest> {
    let verb = http_client_verb(call)?;
    let argument = jsquery::iter_arguments(call).next()?;
    let path = request_path(call, &argument)?;
    Some(ApiRequest {
        verb,
        path,
        argument,
    })
}

/// The name of the type that stands for what an Admin API route answers:
/// `AdminApiResponse<"get", "/api/_info/me">`. Which controller that is and
/// what it returns is only known with the PHP code. A third argument tells
/// that `ApiService.handleResponse()` read the response.
pub const API_RESPONSE_TYPE: &str = "AdminApiResponse";
/// Stands for [`API_PATH_WILDCARD`] in such a type.
const TYPE_WILDCARD: &str = "%";

/// The [`API_RESPONSE_TYPE`] of the only request `function` sends.
pub(crate) fn api_response_type(function: &SyntaxNode, handled: bool) -> Option<String> {
    let mut calls =
        jsquery::iter_calls(function, &[]).filter(|call| http_client_verb(call).is_some());
    let call = calls.next().filter(|_| calls.next().is_none())?;
    let ApiRequest { verb, path, .. } = any_api_request(&call)?;
    let path = format!("/{}", segments(&path).join("/"));
    if path.contains(['"', '\\', '%', '<', '>']) {
        return None;
    }
    let path = path.replace(WILDCARD, TYPE_WILDCARD);
    let handled = if handled { ", \"handled\"" } else { "" };
    Some(format!(
        "{API_RESPONSE_TYPE}<\"{verb}\", \"{path}\"{handled}>"
    ))
}

/// The request an [`API_RESPONSE_TYPE`] with these arguments stands for:
/// verb, path, and whether `handleResponse()` read it.
pub fn api_response_type_request(arguments: &[String]) -> Option<(String, String, bool)> {
    let (verb, path) = (arguments.first()?, arguments.get(1)?);
    let text = |argument: &str| argument.trim().trim_matches(['"', '\'']).to_owned();
    Some((
        text(verb),
        text(path).replace(TYPE_WILDCARD, WILDCARD),
        arguments.len() > 2,
    ))
}

/// Whether `path` is `/api/_…`: a declared action, not an entity endpoint.
pub fn is_api_action_path(path: &str) -> bool {
    is_action_path(&segments(path))
}

/// Whether the route path `route` can answer the requested `path`.
pub fn api_route_answers(route: &str, path: &str) -> bool {
    path_matches(&segments(route), &segments(path))
}

/// Whether the route path `route` is the one `path` requests: as
/// [`api_route_answers`], but a part of the request that is only known at
/// runtime has to stand where the route has a placeholder. A request to
/// `/api/_action/{…}` is no caller of every action.
pub fn api_route_is_requested(route: &str, path: &str) -> bool {
    let (route, requested) = (segments(route), segments(path));
    path_matches(&route, &requested)
        && requested
            .iter()
            .enumerate()
            .filter(|(_, segment)| segment.contains(WILDCARD))
            .all(|(index, _)| {
                route
                    .get(index)
                    .or(route.last())
                    .is_some_and(|segment| segment.contains('{'))
            })
}

/// Whether a file can hold Administration requests: script code of an
/// Administration, tests aside, which request paths of their mocks.
pub fn is_api_request_file(path: &str) -> bool {
    let path = path.replace('\\', "/");
    let name = path.rsplit('/').next().unwrap_or(&path).to_lowercase();
    path.contains("Resources/app/administration")
        && (name.ends_with(".js") || name.ends_with(".ts"))
        && !name.contains(".spec.")
        && !name.contains(".test.")
}

fn trimmed(node: &SyntaxNode) -> String {
    node.text().to_string().trim().to_owned()
}

/// `get`, `post`, … when `call` is `<something>.httpClient.<verb>(…)`.
fn http_client_verb(call: &SyntaxNode) -> Option<String> {
    let callee =
        jsquery::call_callee(call).filter(|callee| callee.kind() == JS_MEMBER_EXPRESSION)?;
    let verb = jsquery::call_method_name(call)?;
    if !VERBS.contains(&verb.as_str()) {
        return None;
    }
    let object = callee.children().next()?;
    let object: String = trimmed(&object)
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    (object == "httpClient" || object.ends_with(".httpClient")).then_some(verb)
}

/// The path segments of a request or route path, without the query.
fn segments(path: &str) -> Vec<String> {
    let path = path.split(['?', '#']).next().unwrap_or(path);
    path.split('/')
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `/api/_action/…`: a declared action, not a generic entity endpoint.
fn is_action_path(segments: &[String]) -> bool {
    matches!(segments, [api, first, ..] if api == "api" && first.starts_with('_'))
}

/// Whether a route path can answer the requested path. A placeholder
/// matches any segment, and as the last route segment also several: its
/// requirement may allow slashes.
fn path_matches(route: &[String], requested: &[String]) -> bool {
    let placeholder = |segment: &String| segment.contains('{');
    let unknown = |segment: &String| segment.contains(WILDCARD);
    if requested.len() < route.len() {
        // Trailing placeholders may have defaults.
        return route[requested.len()..].iter().all(placeholder)
            && route.iter().zip(requested).all(|(route, requested)| {
                placeholder(route) || unknown(requested) || route == requested
            });
    }
    if requested.len() > route.len() && !route.last().is_some_and(placeholder) {
        return false;
    }
    route
        .iter()
        .zip(requested)
        .all(|(route, requested)| placeholder(route) || unknown(requested) || route == requested)
}

/// The path a call requests, as `/api/…` with [`WILDCARD`] for what is only
/// known at runtime. `None` when the path cannot be told.
fn request_path(call: &SyntaxNode, argument: &SyntaxNode) -> Option<String> {
    let mut children = argument.children();
    let expression = children.next().filter(|_| children.next().is_none())?;
    let value = match expression.kind() {
        JS_STRING => expression,
        JS_IDENTIFIER => local_constant(call, &trimmed(&expression))?,
        _ => return None,
    };
    let text = trimmed(&value);
    let path = if text.starts_with('`') {
        template_path(&text, call)?
    } else {
        jsquery::string_value(&value)
    };
    if path.is_empty() || path.starts_with(WILDCARD) || path.contains("://") {
        return None;
    }
    let path = format!("/{}", path.trim_start_matches('/'));
    Some(if path == "/api" || path.starts_with("/api/") {
        path
    } else {
        format!("/api{path}")
    })
}

/// The function `node` is in.
fn enclosing_function(node: &SyntaxNode) -> Option<SyntaxNode> {
    node.ancestors()
        .skip(1)
        .find(|ancestor| matches!(ancestor.kind(), JS_METHOD | JS_FUNCTION | JS_ARROW_FUNCTION))
}

/// The string a `const name = '…'` of the enclosing function holds, when it
/// is the only declaration of that name there.
fn local_constant(call: &SyntaxNode, name: &str) -> Option<SyntaxNode> {
    let function = enclosing_function(call)?;
    let mut declarations = jsquery::nodes(&function, &[JS_VARIABLE_DECLARATION])
        .into_iter()
        .filter(|declaration| {
            declaration
                .children()
                .next()
                .is_some_and(|binding| binding.kind() == JS_IDENTIFIER && trimmed(&binding) == name)
        });
    let declaration = declarations
        .next()
        .filter(|_| declarations.next().is_none())?;
    let constant = declaration
        .children_with_tokens()
        .filter_map(|element| element.into_token())
        .any(|token| token.kind() == TK_KEYWORD && token.text() == "const");
    let mut children = declaration.children().skip(1);
    let value = children.next().filter(|_| children.next().is_none())?;
    (constant && value.kind() == JS_STRING).then_some(value)
}

/// A template string as a path: `${this.getApiBasePath()}` is the endpoint
/// of the service, any other interpolation is a [`WILDCARD`].
fn template_path(template: &str, call: &SyntaxNode) -> Option<String> {
    let body = template.strip_prefix('`')?.strip_suffix('`')?;
    let mut path = String::new();
    let mut rest = body;
    while let Some(start) = rest.find("${") {
        path.push_str(&rest[..start]);
        let expression = &rest[start + 2..];
        let mut depth = 1usize;
        let end = expression.char_indices().find_map(|(index, character)| {
            match character {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(index)
        })?;
        let inner: String = expression[..end]
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect();
        let base_path = inner
            .strip_prefix("this.getApiBasePath(")
            .and_then(|arguments| arguments.strip_suffix(')'));
        if let Some(arguments) = base_path {
            path.push('/');
            path.push_str(&base_path_of(
                service_endpoint(call)?.trim_matches('/'),
                arguments,
            )?);
        } else if inner == "this.apiEndpoint" {
            // The endpoint as the service was given it, without a slash.
            path.push_str(service_endpoint(call)?.trim_matches('/'));
        } else if inner.contains("getApiBasePath") {
            return None;
        } else {
            path.push_str(WILDCARD);
        }
        rest = &expression[end + 1..];
    }
    path.push_str(rest);
    Some(path)
}

/// `getApiBasePath(id, prefix)`: `prefix/endpoint/id`. `None` when either
/// is no literal and could be empty as well.
fn base_path_of(endpoint: &str, arguments: &str) -> Option<String> {
    let mut arguments = arguments.split(',');
    let id = arguments.next().unwrap_or_default();
    let prefix = arguments.next().unwrap_or_default();
    if arguments.next().is_some() || arguments_nest(id) || arguments_nest(prefix) {
        return None;
    }
    let literal = |argument: &str| {
        let quoted = argument.strip_prefix('\'')?.strip_suffix('\'')?;
        Some(quoted.trim_matches('/').to_owned())
    };
    let id = match id {
        "" | "null" | "undefined" => String::new(),
        id => literal(id).unwrap_or_else(|| WILDCARD.to_owned()),
    };
    let prefix = match prefix {
        "" => String::new(),
        prefix => literal(prefix)?,
    };
    let mut parts = vec![prefix.as_str(), endpoint, id.as_str()];
    parts.retain(|part| !part.is_empty());
    Some(parts.join("/"))
}

fn arguments_nest(argument: &str) -> bool {
    argument.contains(['(', '[', '{', '"', '`'])
}

/// The `apiEndpoint` of the `ApiService` class `node` is in: the default of
/// the constructor parameter, or the literal passed to `super()`.
fn service_endpoint(node: &SyntaxNode) -> Option<String> {
    let class = node.ancestors().find(|ancestor| {
        ancestor.kind() == JS_FUNCTION
            && ancestor
                .children_with_tokens()
                .filter_map(|element| element.into_token())
                .any(|token| token.kind() == TK_KEYWORD && token.text() == "class")
    })?;
    let constructor = jsquery::nodes(&class, &[JS_METHOD])
        .into_iter()
        .find(|method| jsquery::property_name(method).as_deref() == Some("constructor"))?;
    let parameter = jsquery::nodes(&constructor, &[JS_ARGUMENT])
        .into_iter()
        .find_map(|argument| {
            let mut children = argument.children();
            let name = children.next()?;
            let value = children.next()?;
            (name.kind() == JS_IDENTIFIER
                && trimmed(&name) == "apiEndpoint"
                && value.kind() == JS_STRING)
                .then(|| jsquery::string_value(&value))
        });
    parameter.or_else(|| {
        jsquery::iter_calls(&constructor, &[])
            .find(|call| jsquery::call_name(call).as_deref() == Some("super"))
            .and_then(|call| jsquery::argument_expression(&call, 2))
            .filter(|endpoint| endpoint.kind() == JS_STRING && !trimmed(endpoint).contains("${"))
            .map(|endpoint| jsquery::string_value(&endpoint))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_paths_answer_requested_paths() {
        let segments = |path: &str| segments(&path.replace('*', WILDCARD));
        for (route, requested, expected) in [
            ("/api/_action/swag/run", "/api/_action/swag/run", true),
            ("/api/_action/swag/run", "/api/_action/swag/run?x=1", true),
            ("/api/_action/swag/run", "/api/_action/swag/other", false),
            (
                "/api/_action/order/{id}/state",
                "/api/_action/order/*/state",
                true,
            ),
            (
                "/api/_action/order/{id}/state",
                "/api/_action/order/abc/state",
                true,
            ),
            (
                "/api/_action/order/{id}/state",
                "/api/_action/order/*/other",
                false,
            ),
            ("/api/_action/swag/run", "/api/_action/*/run", true),
            // A last placeholder may take the rest, and may be left out.
            ("/api/_action/proxy/{path}", "/api/_action/proxy/a/b", true),
            ("/api/_action/list/{page}", "/api/_action/list", true),
            ("/api/_action/list/{page}/x", "/api/_action/list", false),
            ("/api/_action/swag", "/api/_action/swag/more", false),
        ] {
            assert_eq!(
                path_matches(&segments(route), &segments(requested)),
                expected,
                "{route} <- {requested}"
            );
        }
        for (route, requested, expected) in [
            (
                "/api/_action/order/{id}/state",
                "/api/_action/order/*/state",
                true,
            ),
            (
                "/api/_action/order/{id}/state",
                "/api/_action/order/abc/state",
                true,
            ),
            (
                "/api/_action/proxy/{path}",
                "/api/_action/proxy/*/more",
                true,
            ),
            // What is only known at runtime names no particular action.
            ("/api/_action/index", "/api/_action/*", false),
            ("/api/_action/swag/run", "/api/_action/*/run", false),
        ] {
            assert_eq!(
                api_route_is_requested(route, &requested.replace('*', WILDCARD)),
                expected,
                "{route} <- {requested}"
            );
        }
        assert!(is_action_path(&segments("/api/_action/x")));
        assert!(is_action_path(&segments("/api/_info/version")));
        assert!(!is_action_path(&segments("/api/product")));
        assert!(!is_action_path(&segments("/store-api/_action/x")));
    }
}
