//! The shapes of classes and of the services a module exports by default: an
//! object, or a function returning one.

use crate::*;

/// `export default` objects with one of these describe a component, a module
/// or a plugin rather than a service.
const CONFIGURATION_KEYS: [&str; 12] = [
    "template", "data", "props", "methods", "computed", "extends", "mixins", "inject", "setup",
    "render", "install", "routes",
];

/// The classes and default-exported services of a script. They are only
/// known where the script is imported.
pub fn parse_javascript_value_declarations(
    root: &SyntaxNode,
    source: &str,
    file_path: &str,
    line_index: &LineIndex,
) -> Vec<AdminTypeDeclaration> {
    // Utilities have declarations of their own.
    if is_shopware_utility_source(file_path) {
        return Vec::new();
    }
    let mut result = Vec::new();
    let mut default_export = None;
    for statement in root.children() {
        if statement.kind() == jssyntax::JS_EXPORT_DEFAULT {
            default_export = statement.first_child();
        }
        let Some(class) = statement
            .children()
            .find(|child| javascript_class_header(child).is_some())
        else {
            continue;
        };
        let mut declaration = class_declaration(&class, file_path, line_index);
        if declaration.name.is_empty()
            && statement.kind() == jssyntax::JS_VARIABLE_DECLARATION
            && let Some(name) = first_direct_identifier(&statement)
        {
            declaration.name = jsquery::identifier_text(&name).unwrap_or_default();
        }
        if statement.kind() == jssyntax::JS_EXPORT_DEFAULT {
            declaration.default = true;
            if declaration.name.is_empty() {
                declaration.name = "default".to_owned();
            }
        }
        if !declaration.name.is_empty() {
            result.push(declaration);
        }
    }
    if registers_services(source) {
        for call in jsquery::iter_calls(root, &[]) {
            if service_registration_kind(&call).is_some()
                && let Some((name, mut service)) =
                    inline_service(root, &call, file_path, line_index)
            {
                service.name = name;
                service.default = false;
                result.push(service);
            }
        }
    }
    let Some(mut exported) = default_export else {
        return result;
    };
    let mut name = String::new();
    if exported.kind() == jssyntax::JS_IDENTIFIER {
        name = jsquery::identifier_text(&exported).unwrap_or_default();
        if let Some(class) = result.iter_mut().find(|class| class.name == name) {
            class.default = true;
            return result;
        }
        let Some(value) = bound_value(root, None, &name) else {
            return result;
        };
        exported = value;
    }
    if let Some(mut service) = default_service(root, &exported, file_path, line_index) {
        if name.is_empty() {
            name = first_direct_identifier(&exported)
                .filter(|_| exported.kind() == jssyntax::JS_FUNCTION)
                .and_then(|name| jsquery::identifier_text(&name))
                .unwrap_or_else(|| "default".to_owned());
        }
        service.name = name;
        result.push(service);
    }
    result
}

/// Whether the text of a script contains a service registration.
pub fn registers_services(source: &str) -> bool {
    source.contains("addServiceProvider") || source.contains("Service().register")
}

/// The type name of a service whose factory returns an object of its own:
/// `addServiceProvider('menuService', () => ({ … }))`.
pub fn inline_service_name(root: &SyntaxNode, call: &SyntaxNode) -> Option<String> {
    inline_service(root, call, "", &LineIndex::new("")).map(|(name, _)| name)
}

fn inline_service(
    root: &SyntaxNode,
    call: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
) -> Option<(String, AdminTypeDeclaration)> {
    let name = jsquery::string_value(&jsquery::string_argument(call, 0)?);
    let first = name.chars().next()?;
    let factory = jsquery::argument_expression(call, 1).filter(|factory| {
        matches!(
            factory.kind(),
            jssyntax::JS_FUNCTION | jssyntax::JS_ARROW_FUNCTION
        )
    })?;
    let service = default_service(root, &factory, file_path, line_index)
        .filter(|service| service.alias.is_empty())?;
    let name = format!("{}{}", first.to_uppercase(), &name[first.len_utf8()..]);
    is_static_vue_identifier(&name).then_some((name, service))
}

/// The names of the API service classes below `core/service/api`. Shopware
/// registers each under the `name` its constructor sets.
pub fn parse_admin_api_services(
    root: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
) -> Vec<AdminService> {
    // Extensions register their services themselves.
    let path = filepath::to_slash(file_path).to_lowercase();
    if !path.contains("administration/resources/app/administration/src/core/service/api/")
        || is_admin_test_path(&path)
    {
        return Vec::new();
    }
    let mut result = Vec::new();
    for class in root.children().flat_map(|statement| statement.children()) {
        let Some((name, _)) = javascript_class_header(&class) else {
            continue;
        };
        for (target, value) in constructor_writes(&class) {
            if jsquery::identifier_text(&target).as_deref() != Some("name")
                || value.kind() != jssyntax::JS_STRING
            {
                continue;
            }
            let service = jsquery::string_value(&value);
            if !service.is_empty() {
                result.push(AdminService {
                    name: service,
                    kind: AdminServiceRegistrationKind::Provider,
                    file_path: file_path.to_owned(),
                    line: utility_node_line(&value, line_index),
                    implementation_name: name.clone(),
                    implementation_path: file_path.to_owned(),
                });
            }
        }
    }
    result
}

/// The name and the base class of a class; `None` for any other node.
fn javascript_class_header(node: &SyntaxNode) -> Option<(String, String)> {
    if node.kind() != jssyntax::JS_FUNCTION {
        return None;
    }
    let mut header = String::new();
    for element in node.children_with_tokens() {
        if element.kind() == jssyntax::JS_BLOCK {
            break;
        }
        if let Some(token) = element.into_token()
            && token.kind() != jssyntax::TK_LINE_COMMENT
            && token.kind() != jssyntax::TK_BLOCK_COMMENT
        {
            header.push_str(token.text());
        }
    }
    let header = header.trim().strip_prefix("class")?;
    // `class A<T extends B>` has no base class.
    let (own, base) = header
        .match_indices(" extends ")
        .map(|(at, word)| (&header[..at], &header[at + word.len()..]))
        .find(|(own, _)| own.matches('<').count() == own.matches('>').count())
        .unwrap_or((header, ""));
    let own = own.trim();
    let end = own
        .bytes()
        .position(|byte| !is_vue_identifier_part(byte))
        .unwrap_or(own.len());
    let base = base.split(" implements ").next().unwrap_or_default();
    Some((own[..end].to_owned(), base.trim().to_owned()))
}

/// The class around `node` with everything `this` offers in it, private
/// members included.
pub fn enclosing_javascript_class(
    node: &SyntaxNode,
    file_path: &str,
    line_index: impl FnOnce() -> LineIndex,
) -> Option<AdminTypeDeclaration> {
    for ancestor in node.ancestors() {
        match ancestor.kind() {
            // `this` is the object here.
            jssyntax::JS_METHOD
                if ancestor
                    .parent()
                    .is_some_and(|parent| parent.kind() == jssyntax::JS_OBJECT) =>
            {
                return None;
            }
            jssyntax::JS_FUNCTION => {
                let (name, base) = javascript_class_header(&ancestor)?;
                return Some(AdminTypeDeclaration {
                    name,
                    extends: Vec::from_iter((!base.is_empty()).then_some(base)),
                    members: class_members(&ancestor, file_path, &line_index(), true),
                    file_path: file_path.to_owned(),
                    ..Default::default()
                });
            }
            _ => {}
        }
    }
    None
}

fn class_declaration(
    class: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
) -> AdminTypeDeclaration {
    let (name, base) = javascript_class_header(class).unwrap_or_default();
    AdminTypeDeclaration {
        name,
        file_path: file_path.to_owned(),
        line: utility_node_line(class, line_index),
        members: class_members(class, file_path, line_index, false),
        extends: Vec::from_iter((!base.is_empty()).then_some(base)),
        interface: true,
        // Code can add members to an instance.
        open: true,
        module_value: true,
        ..Default::default()
    }
}

/// The words before the name of a class member.
fn member_modifiers(member: &SyntaxNode) -> Vec<String> {
    member
        .children_with_tokens()
        .take_while(|element| element.as_node().is_none())
        .filter_map(|element| element.into_token())
        .filter(|token| matches!(token.kind(), jssyntax::TK_KEYWORD | jssyntax::TK_IDENTIFIER))
        .map(|token| token.text().to_owned())
        .collect()
}

fn class_members(
    class: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
    private: bool,
) -> Vec<TwigVueMember> {
    let mut result: Vec<TwigVueMember> = Vec::new();
    let Some(body) = direct_javascript_block(class) else {
        return result;
    };
    let mut previous_end = None;
    for member in body.children() {
        let after_error = previous_end == Some(member.text_range().start());
        previous_end = (member.kind() == jssyntax::ERROR).then(|| member.text_range().end());
        if !matches!(member.kind(), jssyntax::JS_METHOD | jssyntax::JS_PROPERTY) || after_error {
            // `#name` is an error followed by a member.
            continue;
        }
        let Some(name) = jsquery::property_name_node(&member) else {
            continue;
        };
        let modifiers = member_modifiers(&member);
        let has = |word: &str| modifiers.iter().any(|modifier| modifier == word);
        if has("static") || has("set") || !private && has("private") {
            continue;
        }
        if jsquery::property_name(&member).as_deref() == Some("constructor") {
            continue;
        }
        let type_ = if member.kind() == jssyntax::JS_METHOD {
            let signature = service_method_signature(&member);
            if has("get") {
                vue_callable_return_type(&signature)
            } else {
                signature
            }
        } else {
            class_field_type(&member, &name)
        };
        add_member(
            &mut result,
            service_member(&name, &member, type_, file_path, line_index),
        );
    }
    for (target, value) in constructor_writes(class) {
        let mut type_ = String::new();
        if let Some(name) = jsquery::identifier_text(&value)
            && let Some((_, parameter)) = value
                .ancestors()
                .find(|ancestor| ancestor.kind() == jssyntax::JS_METHOD)
                .and_then(|constructor| javascript_function_parameter(&constructor, &name))
        {
            type_ = parameter.declared_type;
        } else if value.kind() != jssyntax::JS_IDENTIFIER {
            type_ = vue_expression_type(&value, None);
        }
        add_member(
            &mut result,
            service_member(&target, &value, type_, file_path, line_index),
        );
    }
    result.sort_by(|left, right| left.name.cmp(&right.name));
    result
}

fn add_member(members: &mut Vec<TwigVueMember>, member: TwigVueMember) {
    match members.iter_mut().find(|known| known.name == member.name) {
        Some(known) if known.type_.is_empty() => known.type_ = member.type_,
        Some(_) => {}
        None if member.name.is_empty() => {}
        None => members.push(member),
    }
}

/// `this.name = value` statements of the constructor: the name and the value.
fn constructor_writes(class: &SyntaxNode) -> Vec<(SyntaxNode, SyntaxNode)> {
    let Some(block) = direct_javascript_block(class)
        .and_then(|body| {
            body.children().find(|member| {
                member.kind() == jssyntax::JS_METHOD
                    && jsquery::property_name(member).as_deref() == Some("constructor")
            })
        })
        .and_then(|constructor| direct_javascript_block(&constructor))
    else {
        return Vec::new();
    };
    block
        .children()
        .filter(|statement| statement.kind() == jssyntax::JS_EXPRESSION_STATEMENT)
        .filter_map(|statement| {
            let assigned = statement
                .children_with_tokens()
                .filter_map(|element| element.into_token())
                .find(|token| token.kind() == jssyntax::TK_OPERATOR)?;
            if assigned.text() != "=" {
                return None;
            }
            let mut children = statement.children();
            let target = children.next()?;
            let value = children.next()?;
            let mut parts = target.children();
            let receiver = parts.next()?;
            if target.kind() != jssyntax::JS_MEMBER_EXPRESSION
                || javascript_trimmed_node_text(&receiver) != "this"
            {
                return None;
            }
            Some((parts.next()?, value))
        })
        .collect()
}

/// `name: Type`, or the type of the value in `name = value`.
fn class_field_type(field: &SyntaxNode, name: &SyntaxNode) -> String {
    let after = usize::from(name.text_range().end() - field.text_range().start());
    let text = field.text_string();
    let rest = text[after..].trim_start();
    let rest = rest.strip_prefix(['?', '!']).unwrap_or(rest).trim_start();
    if let Some(declared) = rest.strip_prefix(':') {
        let mut end = 0;
        // Not the arrow of a function type.
        while let Some(equals) = index_admin_type_token(declared, end, b'=') {
            if !declared[equals..].starts_with("=>") {
                return declared[..equals].trim().to_owned();
            }
            end = equals + 2;
        }
        return declared.trim().to_owned();
    }
    match jsquery::property_value(field) {
        Some(value)
            if matches!(
                value.kind(),
                jssyntax::JS_ARROW_FUNCTION | jssyntax::JS_FUNCTION
            ) =>
        {
            service_method_signature(&value)
        }
        _ => vue_property_value_type(field, None),
    }
}

/// The signature of a method. What is only known to be a promise, such as an
/// API response, is `Promise<unknown>`.
fn service_method_signature(method: &SyntaxNode) -> String {
    let text = javascript_trimmed_node_text(method);
    let Some((parameters, mut return_type)) = vue_method_header(&text) else {
        return String::new();
    };
    // `@returns {Promise<T>}` of a generic JSDoc block says nothing either.
    let stated = if return_type.is_empty() {
        vue_method_return_type(method, None)
    } else {
        return_type.clone()
    };
    if says_nothing(&stated)
        && let Some(known) = vue_method_return_expressions(method)
            .iter()
            .find_map(|value| returned_promise(value, method))
    {
        return_type = known;
    }
    if return_type.is_empty() {
        let promise = |type_: &str| type_.starts_with("Promise<") || type_ == "Promise";
        return_type = vue_method_return_type(method, None);
        if matches!(return_type.as_str(), "" | "Object") {
            let returned = vue_method_return_expressions(method);
            let objects = object_types(&returned);
            if !objects.is_empty() {
                return_type = objects;
            } else if return_type.is_empty() {
                return_type = returned
                    .iter()
                    .find_map(|value| returned_promise(value, method))
                    .unwrap_or_else(|| "unknown".to_owned());
            }
        }
        let asynchronous = text
            .split_once('(')
            .map(|(head, _)| head)
            .is_some_and(|head| head.split_whitespace().any(|word| word == "async"));
        if asynchronous && !promise(&return_type) {
            return_type = format!("Promise<{return_type}>");
        }
    }
    format!("({parameters}) => {return_type}")
}

fn says_nothing(return_type: &str) -> bool {
    let value = admin_type_generic_inner(return_type, "Promise");
    matches!(
        value.as_deref().unwrap_or(return_type).trim(),
        "T" | "any" | "*" | "unknown" | "Promise" | "Object" | "object"
    )
}

/// What an HTTP request resolves to when nothing reads the response first.
fn http_response(data: &str) -> String {
    format!(
        "Promise<{{ data: {data}; status: number; statusText: string; headers: unknown; \
         [key: string]: unknown }}>"
    )
}

/// The type of an expression that is evidently a promise, returned by `method`.
fn returned_promise(expression: &str, method: &SyntaxNode) -> Option<String> {
    let unknown = "Promise<unknown>".to_owned();
    if expression.starts_with("new Promise") || expression.starts_with("Promise.") {
        return Some(unknown);
    }
    let (expression, arguments) = without_type_arguments(expression);
    let request = ["this.httpClient", "this.client"]
        .into_iter()
        .find_map(|client| expression.strip_prefix(client))
        .filter(|rest| rest.trim_start().starts_with('.'));
    let chain = match request {
        Some(chain) => chain,
        // `(cache as Cache).query(…)`, `cache.query(…)`
        None if expression.starts_with('(') => {
            &expression[matching_slot_delimiter(&expression, 0, b'(', b')')? + 1..]
        }
        None => &expression[expression.find('.')?..],
    };
    let (mut segments, end) = vue_static_expression_segments(chain, 0)?;
    if !chain[end..].trim().is_empty() || !segments.last()?.called {
        return None;
    }
    let handled = segments.len();
    while segments
        .last()
        .is_some_and(|last| matches!(last.name.as_str(), "catch" | "finally"))
    {
        segments.pop();
    }
    let data = |handled: bool| {
        let stated = arguments
            .first()
            .filter(|type_| !matches!(type_.as_str(), "any" | "unknown" | "$TSFixMe"));
        stated
            .cloned()
            .or_else(|| api_response_type(method, handled))
            .unwrap_or_else(|| "unknown".to_owned())
    };
    match segments.last() {
        Some(last) if last.name == "then" => {
            if request.is_some()
                && segments.len() == 2
                && let Some(read) = read_response(&last.arguments)
            {
                let type_ = match read {
                    ReadResponse::As(type_) => type_,
                    ReadResponse::Handled => data(true),
                    ReadResponse::Data => data(false),
                };
                return Some(format!("Promise<{type_}>"));
            }
            Some(format!("Promise<{}>", callback_result(&last.arguments)))
        }
        Some(_) if request.is_some() && segments.len() == 1 => Some(http_response(&data(false))),
        _ => (segments.len() < handled).then_some(unknown),
    }
}

/// How a callback hands on the response it is given.
enum ReadResponse {
    /// `response.data`
    Data,
    /// `ApiService.handleResponse(response)`
    Handled,
    /// Either of them with a type.
    As(String),
}

/// What `callback` makes of a response; `None` when it does anything else.
fn read_response(callback: &str) -> Option<ReadResponse> {
    let body = callback.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ';' | '}'));
    if callback.matches("return ").count() > 1 {
        return None;
    }
    if let Some(type_) = body
        .rsplit_once(".data as ")
        .map(|(_, type_)| type_.trim())
        .filter(|type_| !type_.is_empty())
    {
        // The trimmed braces can belong to the type.
        return (!type_.contains('{')).then(|| ReadResponse::As(type_.to_owned()));
    }
    if body.ends_with(".data") {
        return Some(ReadResponse::Data);
    }
    let start = body.rfind("handleResponse")?;
    let (call, types) = without_type_arguments(&body[start..]);
    let read = !call.contains(';')
        && (call == "handleResponse"
            || call.starts_with("handleResponse(") && call.ends_with(')')
            || call.starts_with("handleResponse.bind("));
    read.then(|| match types.into_iter().next() {
        Some(type_) => ReadResponse::As(type_),
        None => ReadResponse::Handled,
    })
}

/// `client.get<T>(url)` without its type arguments, and those.
fn without_type_arguments(expression: &str) -> (String, Vec<String>) {
    let mut value = expression.to_owned();
    let mut arguments = Vec::new();
    while let Some(open) = index_vue_top_level_operator(&value, "<")
        && let Some(close) = matching_slot_delimiter(&value, open, b'<', b'>')
        && value[close + 1..].starts_with('(')
    {
        arguments.push(value[open + 1..close].trim().to_owned());
        value.replace_range(open..=close, "");
    }
    (value, arguments)
}

/// The objects a callback returns.
fn callback_result(callback: &str) -> String {
    let mut result = String::new();
    if callback.contains("return {") || callback.contains("=> ({") {
        let root = swlsp_parser_js::parse(callback).root();
        if let Some(function) = jsquery::nodes(&root, &[jssyntax::JS_ARROW_FUNCTION]).first() {
            result = object_types(&vue_method_return_expressions(function));
        }
    }
    if result.is_empty() {
        "unknown".to_owned()
    } else {
        result
    }
}

/// The type of returned object literals; empty when one is something else or
/// spreads values, which can hold more fields.
fn object_types(returned: &[String]) -> String {
    let mut result = String::new();
    for value in returned {
        let value = value.trim_start_matches('(');
        if !value.starts_with('{') || value.contains("...") {
            return String::new();
        }
        let root = swlsp_parser_js::parse(&format!("({value}")).root();
        let object = jsquery::nodes(&root, &[jssyntax::JS_OBJECT])
            .into_iter()
            .next();
        let type_ = object.map_or_else(String::new, |object| vue_expression_type(&object, None));
        if !type_.starts_with('{') {
            return String::new();
        }
        result = merge_vue_types(&[&result, &type_]);
    }
    result
}

fn service_member(
    name: &SyntaxNode,
    documented: &SyntaxNode,
    type_: String,
    file_path: &str,
    line_index: &LineIndex,
) -> TwigVueMember {
    let text = documented.text_string();
    let start =
        usize::from(documented.range_trimmed_trivia().start() - documented.text_range().start());
    let documentation = admin_type_field_documentation(&text, start);
    TwigVueMember {
        name: match name.kind() {
            jssyntax::JS_STRING => jsquery::string_value(name),
            _ => jsquery::identifier_text(name).unwrap_or_default(),
        },
        type_,
        documentation,
        definition_path: file_path.to_owned(),
        definition_line: utility_node_line(name, line_index),
        definition_range: component_member_name_range(Some(name), line_index),
        ..Default::default()
    }
}

/// The value `name` has in `scope`, or else at the top level: a function, or
/// what a variable starts with.
fn bound_value(root: &SyntaxNode, scope: Option<&SyntaxNode>, name: &str) -> Option<SyntaxNode> {
    let body = scope.and_then(direct_javascript_block);
    [body.as_ref(), Some(root)]
        .into_iter()
        .flatten()
        .flat_map(|block| block.children())
        .find_map(|statement| {
            if statement.kind() == jssyntax::JS_VARIABLE_DECLARATION {
                let binding = first_direct_identifier(&statement)?;
                return (jsquery::identifier_text(&binding).as_deref() == Some(name))
                    .then(|| statement.children().nth(1))?;
            }
            statement.children().find(|function| {
                function.kind() == jssyntax::JS_FUNCTION
                    && first_direct_identifier(function)
                        .and_then(|binding| jsquery::identifier_text(&binding))
                        .as_deref()
                        == Some(name)
            })
        })
}

fn without_parentheses(node: SyntaxNode) -> SyntaxNode {
    match node.kind() {
        jssyntax::JS_PARENTHESIZED => node.first_child().unwrap_or(node),
        _ => node,
    }
}

/// The object, or the one the function `exported` returns, as a type.
fn default_service(
    root: &SyntaxNode,
    exported: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
) -> Option<AdminTypeDeclaration> {
    let mut result = AdminTypeDeclaration {
        file_path: file_path.to_owned(),
        line: utility_node_line(exported, line_index),
        default: true,
        interface: true,
        open: true,
        module_value: true,
        ..Default::default()
    };
    let function = matches!(
        exported.kind(),
        jssyntax::JS_FUNCTION | jssyntax::JS_ARROW_FUNCTION
    )
    .then_some(exported);
    let mut object = if let Some(function) = function {
        let declared = vue_method_declared_return_type(function);
        if !matches!(declared.as_str(), "" | "any" | "unknown" | "$TSFixMe") {
            result.interface = false;
            result.alias = declared;
            return Some(result);
        }
        match direct_javascript_block(function) {
            Some(block) => block
                .children()
                .find(|statement| statement.kind() == jssyntax::JS_RETURN_STATEMENT)?
                .first_child()?,
            None => without_parentheses(function.children().last()?),
        }
    } else {
        exported.clone()
    };
    if object.kind() == jssyntax::JS_IDENTIFIER {
        object = bound_value(root, function, &jsquery::identifier_text(&object)?)?;
    }
    if object.kind() != jssyntax::JS_OBJECT {
        return None;
    }
    let properties = jsquery::properties(&object);
    let configuration = properties.iter().any(|property| {
        jsquery::property_name(property)
            .is_some_and(|name| CONFIGURATION_KEYS.contains(&name.as_str()))
    });
    if configuration {
        return None;
    }
    let mut callable = false;
    for property in properties {
        let Some(name) = jsquery::property_name_node(&property) else {
            continue;
        };
        let value = if property.kind() == jssyntax::JS_METHOD {
            Some(property.clone())
        } else {
            let value = jsquery::property_value(&property).unwrap_or_else(|| name.clone());
            match jsquery::identifier_text(&value) {
                Some(bound) if value.kind() == jssyntax::JS_IDENTIFIER => {
                    bound_value(root, function, &bound)
                }
                _ => Some(value),
            }
        };
        let member = match value {
            Some(value)
                if matches!(
                    value.kind(),
                    jssyntax::JS_METHOD | jssyntax::JS_FUNCTION | jssyntax::JS_ARROW_FUNCTION
                ) =>
            {
                callable = true;
                let mut member = service_member(
                    &name,
                    &value,
                    service_method_signature(&value),
                    file_path,
                    line_index,
                );
                // `getItems` in `return { getItems }` is not the function.
                if value.kind() == jssyntax::JS_FUNCTION
                    && let Some(declared) = first_direct_identifier(&value)
                {
                    member.definition_line = utility_node_line(&declared, line_index);
                    member.definition_range =
                        component_member_name_range(Some(&declared), line_index);
                }
                member
            }
            Some(value) => service_member(
                &name,
                &property,
                vue_expression_type(&value, None),
                file_path,
                line_index,
            ),
            None => service_member(&name, &property, String::new(), file_path, line_index),
        };
        add_member(&mut result.members, member);
    }
    callable.then_some(result)
}
