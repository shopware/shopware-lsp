//! Services, stores, directives, filters and CMS registrations.

use std::sync::LazyLock;

use regex::Regex;

use crate::*;

string_enum! {
    pub enum AdminServiceRegistrationKind {
        Provider => "provider",
        Factory => "factory",
    }
}

/// A service registered through `Application.addServiceProvider` or
/// `Service().register`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdminService {
    pub name: String,
    pub kind: AdminServiceRegistrationKind,
    pub file_path: String,
    pub line: u32,
    pub implementation_name: String,
    pub implementation_path: String,
}

string_enum! {
    pub enum AdminCMSRegistrationKind {
        Element => "element",
        Block => "block",
    }
}

/// One statically registered Shopping Experiences element or block.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdminCMSRegistration {
    pub kind: AdminCMSRegistrationKind,
    pub name: String,
    pub label: String,
    pub category: String,
    pub component: String,
    pub config_component: String,
    pub preview_component: String,
    pub slots: Vec<AdminCMSReference>,
    pub default_config: Option<AdminCmsConfig>,
    pub file_path: String,
    pub line: u32,
    pub name_range: AdminSourceRange,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdminCMSReference {
    /// Slot key in the block's slots object, distinct from its element type.
    pub slot: String,
    pub slot_range: TextRange,
    pub name: String,
    pub range: AdminSourceRange,
}

pub fn admin_cms_key(kind: AdminCMSRegistrationKind, name: &str) -> String {
    format!("{}\x00{}", kind.as_str(), name)
}

string_enum! {
    pub enum AdminStoreMemberKind {
        State => "state",
        Getter => "getter",
        Action => "action",
    }
}

/// A Pinia store registered through `Shopware.Store.register`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdminStore {
    pub name: String,
    /// The constant holding the name (`id: MY_STORE_ID`).
    pub name_constant: String,
    pub file_path: String,
    pub line: u32,
    pub state_type: String,
    pub factory_name: String,
    pub factory_path: String,
    pub members: Vec<AdminStoreMember>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdminStoreMember {
    pub name: String,
    pub kind: AdminStoreMemberKind,
    #[serde(rename = "type")]
    pub type_: String,
    pub open_runtime_shape: bool,
    /// What an undeclared getter returns, read from `this`.
    pub source_expression: String,
    pub file_path: String,
    pub line: u32,
}

/// The setup-style function used by a registered Pinia store, indexed
/// independently from the registration.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdminStoreFactory {
    pub file_path: String,
    /// The declared type of the state it returns (`...state`).
    pub state_type: String,
    pub members: Vec<AdminStoreMember>,
}

impl AdminStore {
    pub fn member(&self, name: &str) -> Option<&AdminStoreMember> {
        self.members.iter().find(|member| member.name == name)
    }
}

static SERVICE_IMPLEMENTATION_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(?-u:\b)return\s+new\s+([A-Za-z_$][A-Za-z0-9_$]*)",
        r"=>\s*new\s+([A-Za-z_$][A-Za-z0-9_$]*)",
        r"(?-u:\b)return\s+([A-Za-z_$][A-Za-z0-9_$]*)\s*\(",
        r"=>\s*([A-Za-z_$][A-Za-z0-9_$]*)\s*\(",
        r"(?-u:\b)return\s+([A-Za-z_$][A-Za-z0-9_$]*)\s*;",
        r"=>\s*([A-Za-z_$][A-Za-z0-9_$]*)\s*$",
    ]
    .iter()
    .map(|pattern| Regex::new(pattern).expect("valid service implementation pattern"))
    .collect()
});

/// 1-based line of the first non-trivia byte of `node`.
fn node_line(node: &SyntaxNode, line_index: &LineIndex) -> u32 {
    line_index
        .position(u32::from(node.range_trimmed_trivia().start()))
        .0
        + 1
}

fn property_value_of(object: Option<&SyntaxNode>, name: &str) -> Option<SyntaxNode> {
    jsquery::property(object?, name).and_then(|property| jsquery::property_value(&property))
}

pub struct AdminRuntimeRegistries {
    pub services: Vec<AdminService>,
    pub stores: Vec<AdminStore>,
    pub store_factory: Option<AdminStoreFactory>,
    pub directives: Vec<AdminDirective>,
    pub filters: Vec<AdminFilter>,
    pub cms_registrations: Vec<AdminCMSRegistration>,
}

pub fn parse_admin_runtime_all_with_analysis(
    root: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
    analysis: &JavaScriptDocumentAnalysis,
) -> AdminRuntimeRegistries {
    let mut services = ServiceRegistrations::new(file_path, line_index);
    let mut stores = Vec::new();
    let mut directives = Vec::new();
    let mut filters = Vec::new();
    let mut cms_registrations = Vec::new();

    for call_info in analysis.call_infos() {
        let call = &call_info.node;
        let name = call_info.name.as_deref().unwrap_or("");
        let method = call_info.method.as_deref().unwrap_or("");

        if let Some(kind) = service_registration_kind_parts(name, method) {
            services.push_call(root, call, kind);
        } else {
            services.push_plain_call(call, name);
        }
        if is_store_register_call(name)
            && let Some(store) = parse_store_registration_body(root, call, file_path, line_index)
        {
            stores.push(store);
        }
        if matches!(name, "Directive.register" | "Shopware.Directive.register")
            && let Some(name_node) = jsquery::string_argument(call, 0)
        {
            let directive_name = jsquery::string_value(&name_node);
            if !directive_name.is_empty() {
                directives.push(AdminDirective {
                    name: directive_name,
                    file_path: file_path.to_owned(),
                    line: node_line(&name_node, line_index),
                    ..Default::default()
                });
            }
        }
        if matches!(name, "Filter.register" | "Shopware.Filter.register")
            && let Some(name_node) = jsquery::string_argument(call, 0)
        {
            let filter_name = jsquery::string_value(&name_node);
            if !filter_name.is_empty() {
                let signature = jsquery::argument_expression(call, 1)
                    .map(|expression| vue_method_signature(&expression, &HashMap::new()))
                    .unwrap_or_default();
                filters.push(AdminFilter {
                    name: filter_name,
                    file_path: file_path.to_owned(),
                    line: node_line(&name_node, line_index),
                    name_range: component_member_name_range(Some(&name_node), line_index),
                    signature,
                });
            }
        }
        if let Some(kind) = match method {
            "registerCmsElement" => Some(AdminCMSRegistrationKind::Element),
            "registerCmsBlock" => Some(AdminCMSRegistrationKind::Block),
            _ => None,
        } && let Some(registration) =
            parse_cms_registration_call(root, call, kind, file_path, line_index)
        {
            cms_registrations.push(registration);
        }
    }

    append_exported_stores(
        root,
        analysis.nodes_of_kind(jssyntax::JS_EXPORT_DEFAULT),
        file_path,
        line_index,
        &mut stores,
    );
    let store_factory = parse_admin_store_factory_from_exports(
        root,
        analysis.nodes_of_kind(jssyntax::JS_EXPORT_DEFAULT),
        file_path,
        line_index,
    );

    AdminRuntimeRegistries {
        services: services.finish(root),
        stores,
        store_factory,
        directives,
        filters,
        cms_registrations,
    }
}

pub fn parse_admin_runtime_registries(
    root: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
) -> (Vec<AdminService>, Vec<AdminStore>) {
    let mut services = ServiceRegistrations::new(file_path, line_index);
    let mut stores = Vec::new();
    for call in jsquery::iter_calls(root, &[]) {
        match service_registration_kind(&call) {
            Some(kind) => services.push_call(root, &call, kind),
            None => {
                services.push_plain_call(&call, &jsquery::call_name(&call).unwrap_or_default());
            }
        }
        if let Some(store) = parse_store_registration(root, &call, file_path, line_index) {
            stores.push(store);
        }
    }
    append_exported_stores(
        root,
        &jsquery::export_defaults(root),
        file_path,
        line_index,
        &mut stores,
    );
    (services.finish(root), stores)
}

pub fn parse_admin_directives(
    root: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
) -> Vec<AdminDirective> {
    let mut result = Vec::new();
    for call in jsquery::iter_calls(root, &["Directive.register", "Shopware.Directive.register"]) {
        let Some(name_node) = jsquery::string_argument(&call, 0) else {
            continue;
        };
        let name = jsquery::string_value(&name_node);
        if name.is_empty() {
            continue;
        }
        result.push(AdminDirective {
            name,
            file_path: file_path.to_owned(),
            line: node_line(&name_node, line_index),
            ..Default::default()
        });
    }
    result
}

pub fn parse_admin_filters(
    root: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
) -> Vec<AdminFilter> {
    let mut result = Vec::new();
    for call in jsquery::iter_calls(root, &["Filter.register", "Shopware.Filter.register"]) {
        let Some(name_node) = jsquery::string_argument(&call, 0) else {
            continue;
        };
        let name = jsquery::string_value(&name_node);
        if name.is_empty() {
            continue;
        }
        let signature = jsquery::argument_expression(&call, 1)
            .map(|expression| vue_method_signature(&expression, &HashMap::new()))
            .unwrap_or_default();
        result.push(AdminFilter {
            name,
            file_path: file_path.to_owned(),
            line: node_line(&name_node, line_index),
            name_range: component_member_name_range(Some(&name_node), line_index),
            signature,
        });
    }
    result
}

pub fn parse_admin_cms_registrations(
    root: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
) -> Vec<AdminCMSRegistration> {
    let mut result = Vec::new();
    for call in jsquery::iter_calls(root, &[]) {
        let kind = match jsquery::call_method_name(&call).as_deref() {
            Some("registerCmsElement") => AdminCMSRegistrationKind::Element,
            Some("registerCmsBlock") => AdminCMSRegistrationKind::Block,
            _ => continue,
        };
        let Some(registration) =
            parse_cms_registration_call(root, &call, kind, file_path, line_index)
        else {
            continue;
        };
        result.push(registration);
    }
    result
}

fn parse_cms_registration_call(
    root: &SyntaxNode,
    call: &SyntaxNode,
    kind: AdminCMSRegistrationKind,
    file_path: &str,
    line_index: &LineIndex,
) -> Option<AdminCMSRegistration> {
    let config = jsquery::object_argument(call, 0);
    let name_node = property_value_of(config.as_ref(), "name")?;
    let mut name = jsquery::string_value(&name_node);
    if name.is_empty() {
        // `const NAME = 'stat-row'; … name: NAME`.
        name = jsquery::identifier_text(&name_node)
            .and_then(|identifier| constant_string_value(root, &identifier))
            .unwrap_or_default();
    }
    if name.is_empty() {
        return None;
    }
    let string_prop = |property: &str| {
        config
            .as_ref()
            .map(|config| string_property(config, property))
            .unwrap_or_default()
    };
    let mut registration = AdminCMSRegistration {
        kind,
        name,
        file_path: file_path.to_owned(),
        line: node_line(&name_node, line_index),
        name_range: component_member_name_range(Some(&name_node), line_index),
        label: string_prop("label"),
        category: string_prop("category"),
        component: string_prop("component"),
        config_component: string_prop("configComponent"),
        preview_component: string_prop("previewComponent"),
        slots: Vec::new(),
        default_config: if kind == AdminCMSRegistrationKind::Element {
            property_value_of(config.as_ref(), "defaultConfig")
                .and_then(|value| cms_config_model::registration_config(root, &value, line_index))
        } else {
            None
        },
    };
    if kind == AdminCMSRegistrationKind::Block
        && let Some(slots) = property_value_of(config.as_ref(), "slots")
        && slots.kind() == jssyntax::JS_OBJECT
    {
        for property in jsquery::properties(&slots) {
            if !property.children().next().is_some_and(|key| {
                matches!(key.kind(), jssyntax::JS_IDENTIFIER | jssyntax::JS_STRING)
            }) {
                continue;
            }
            let mut reference = jsquery::property_value(&property);
            if let Some(value) = reference.as_ref()
                && value.kind() == jssyntax::JS_OBJECT
            {
                reference = property_value_of(Some(value), "type");
            }
            let Some(reference) = reference else {
                continue;
            };
            let name = jsquery::string_value(&reference);
            if name.is_empty() {
                continue;
            }
            let (Some(slot), Some(slot_range)) = (
                jsquery::property_name(&property),
                cms_config_model::key_range(&property),
            ) else {
                continue;
            };
            registration.slots.push(AdminCMSReference {
                slot,
                slot_range,
                name,
                range: component_member_name_range(Some(&reference), line_index),
            });
        }
    }
    Some(registration)
}

pub fn preferred_cms_registrations(values: &[AdminCMSRegistration]) -> Vec<AdminCMSRegistration> {
    prefer_runtime_definitions(values, |value| &value.file_path)
}

/// The service registrations of one file.
struct ServiceRegistrations<'a> {
    file_path: &'a str,
    line_index: &'a LineIndex,
    services: Vec<AdminService>,
    helpers: Vec<ServiceHelper>,
    /// Calls of plain functions with a string, which may be such helpers.
    plain_calls: Vec<(String, SyntaxNode)>,
}

/// A function of the file that registers what it is called with:
/// `registerService('name', Implementation)`.
struct ServiceHelper {
    function: String,
    kind: AdminServiceRegistrationKind,
    name_argument: usize,
    implementation: String,
    implementation_argument: Option<usize>,
}

impl<'a> ServiceRegistrations<'a> {
    fn new(file_path: &'a str, line_index: &'a LineIndex) -> Self {
        Self {
            file_path,
            line_index,
            services: Vec::new(),
            helpers: Vec::new(),
            plain_calls: Vec::new(),
        }
    }

    fn push_call(
        &mut self,
        root: &SyntaxNode,
        call: &SyntaxNode,
        kind: AdminServiceRegistrationKind,
    ) {
        let Some(name) = jsquery::string_argument(call, 0) else {
            self.helpers.extend(service_helper(call, kind));
            return;
        };
        let implementation = match inline_service_name(root, call) {
            Some(inline) => inline,
            None => variable_class(root, service_implementation_name(call)),
        };
        self.push(root, &name, kind, implementation);
    }

    fn push_plain_call(&mut self, call: &SyntaxNode, name: &str) {
        if is_static_vue_identifier(name)
            && name != "require"
            && jsquery::string_argument(call, 0).is_some()
        {
            self.plain_calls.push((name.to_owned(), call.clone()));
        }
    }

    fn push(
        &mut self,
        root: &SyntaxNode,
        name: &SyntaxNode,
        kind: AdminServiceRegistrationKind,
        implementation_name: String,
    ) {
        let service_name = jsquery::string_value(name);
        if service_name.is_empty() {
            return;
        }
        let mut service = AdminService {
            name: service_name,
            kind,
            file_path: self.file_path.to_owned(),
            line: node_line(name, self.line_index),
            implementation_name,
            ..Default::default()
        };
        if !service.implementation_name.is_empty()
            && let Some(import_path) = jsquery::import_path(root, &service.implementation_name)
            && !import_path.is_empty()
        {
            service.implementation_path = resolve_import_path(self.file_path, &import_path);
        }
        self.services.push(service);
    }

    fn finish(mut self, root: &SyntaxNode) -> Vec<AdminService> {
        for helper in std::mem::take(&mut self.helpers) {
            for (function, call) in std::mem::take(&mut self.plain_calls) {
                let name = jsquery::string_argument(&call, helper.name_argument);
                let Some(name) = name.filter(|_| function == helper.function) else {
                    self.plain_calls.push((function, call));
                    continue;
                };
                let implementation = match helper.implementation_argument {
                    Some(argument) => jsquery::argument_expression(&call, argument)
                        .and_then(|class| jsquery::identifier_text(&class))
                        .unwrap_or_default(),
                    None => helper.implementation.clone(),
                };
                self.push(root, &name, helper.kind, implementation);
            }
        }
        self.services.extend(parse_admin_api_services(
            root,
            self.file_path,
            self.line_index,
        ));
        self.services
    }
}

fn service_helper(call: &SyntaxNode, kind: AdminServiceRegistrationKind) -> Option<ServiceHelper> {
    let name = jsquery::argument_expression(call, 0)
        .filter(|name| name.kind() == jssyntax::JS_IDENTIFIER)
        .and_then(|name| jsquery::identifier_text(&name))?;
    let (function, name_argument) = call.ancestors().skip(1).find_map(|function| {
        if !matches!(
            function.kind(),
            jssyntax::JS_FUNCTION | jssyntax::JS_ARROW_FUNCTION
        ) {
            return None;
        }
        let (position, _) = javascript_function_parameter(&function, &name)?;
        Some((function, position))
    })?;
    let named = match function.kind() {
        jssyntax::JS_FUNCTION => function.clone(),
        _ => function
            .parent()
            .filter(|parent| parent.kind() == jssyntax::JS_VARIABLE_DECLARATION)?,
    };
    let implementation = service_implementation_name(call);
    let implementation_argument =
        javascript_function_parameter(&function, &implementation).map(|(position, _)| position);
    Some(ServiceHelper {
        function: jsquery::identifier_text(&first_direct_identifier(&named)?)?,
        kind,
        name_argument,
        implementation,
        implementation_argument,
    })
}

/// The class of the variable `name` when it is one of the file:
/// `let service: Service;` or `const service = new Service()`.
fn variable_class(root: &SyntaxNode, name: String) -> String {
    if name.is_empty() {
        return name;
    }
    for declaration in jsquery::nodes(root, &[jssyntax::JS_VARIABLE_DECLARATION]) {
        let binding = first_direct_identifier(&declaration)
            .filter(|binding| jsquery::identifier_text(binding).as_deref() == Some(&name));
        let Some(binding) = binding else {
            continue;
        };
        let after = usize::from(binding.text_range().end() - declaration.text_range().start());
        let text = declaration.text_string();
        let rest = text[after..].trim_start();
        let class = if let Some(declared) = rest.strip_prefix(':') {
            declared.split(['=', ';']).next().unwrap_or_default()
        } else if let Some(value) = rest.strip_prefix('=') {
            let value = value.trim_start();
            let value = value.strip_prefix("new ").unwrap_or(value);
            value.split_once('(').map_or("", |(class, _)| class)
        } else {
            ""
        };
        let class = class.trim();
        if is_static_vue_identifier(class) {
            return class.to_owned();
        }
    }
    name
}

pub fn service_implementation_name(call: &SyntaxNode) -> String {
    let arguments: Vec<SyntaxNode> = jsquery::iter_arguments(call).collect();
    if arguments.len() < 2 {
        return String::new();
    }
    // The shallow JavaScript parser can recover `() => new X()` as two
    // argument nodes around `new`; inspect the complete factory tail.
    let mut text = String::new();
    for argument in &arguments[1..] {
        text.push_str(&argument.text_string());
    }
    for pattern in SERVICE_IMPLEMENTATION_PATTERNS.iter() {
        if let Some(captures) = pattern.captures(&text)
            && let Some(name) = captures.get(1)
        {
            return name.as_str().to_owned();
        }
    }
    String::new()
}

fn service_registration_kind_parts(
    name: &str,
    method: &str,
) -> Option<AdminServiceRegistrationKind> {
    match method {
        "addServiceProvider" if name.ends_with(".addServiceProvider") => {
            Some(AdminServiceRegistrationKind::Provider)
        }
        "register" if name.ends_with("Service().register") => {
            Some(AdminServiceRegistrationKind::Factory)
        }
        _ => None,
    }
}

pub fn service_registration_kind(call: &SyntaxNode) -> Option<AdminServiceRegistrationKind> {
    let name = jsquery::call_name(call).unwrap_or_default();
    let method = jsquery::call_method_name(call).unwrap_or_default();
    service_registration_kind_parts(&name, &method)
}

pub fn parse_store_registration(
    root: &SyntaxNode,
    call: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
) -> Option<AdminStore> {
    let name = jsquery::call_name(call).unwrap_or_default();
    if !is_store_register_call(&name) {
        return None;
    }
    parse_store_registration_body(root, call, file_path, line_index)
}

fn parse_store_registration_body(
    root: &SyntaxNode,
    call: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
) -> Option<AdminStore> {
    let first = jsquery::argument_expression(call, 0)?;
    let second = jsquery::argument_expression(call, 1);
    if let Some(options) = store_options(root, &first) {
        let name = jsquery::property(&options, "id")
            .and_then(|property| jsquery::property_value(&property))?;
        return parse_store(root, &name, Some(&options), file_path, line_index);
    }
    parse_store(root, &first, second.as_ref(), file_path, line_index)
}

/// Whether `name` registers a Pinia store. `Store.instance` is the registry
/// behind `Shopware.Store` for code that runs before Shopware exists.
pub fn is_store_register_call(name: &str) -> bool {
    matches!(
        name.strip_prefix("Shopware.").unwrap_or(name),
        "Store.register" | "Store.instance.register"
    )
}

/// The object literal at `expression`, also through a constant of the file.
fn store_options(root: &SyntaxNode, expression: &SyntaxNode) -> Option<SyntaxNode> {
    match expression.kind() {
        jssyntax::JS_OBJECT => Some(expression.clone()),
        jssyntax::JS_IDENTIFIER => {
            let name = jsquery::identifier_text(expression)?;
            let (_, declaration) = visible_javascript_constant(expression, &name, root, None)?;
            declaration
                .children()
                .find(|child| child.kind() == jssyntax::JS_OBJECT)
        }
        _ => None,
    }
}

/// The text of a string literal or of a constant of the file holding one.
pub fn javascript_string_constant(expression: &SyntaxNode) -> Option<String> {
    let value = match expression.kind() {
        jssyntax::JS_STRING => jsquery::string_value(expression),
        jssyntax::JS_IDENTIFIER => {
            let name = jsquery::identifier_text(expression)?;
            let root = javascript_root(expression);
            let (binding, _) = visible_javascript_constant(expression, &name, &root, None)?;
            admin_type_string_literal(&binding.initializer)
        }
        _ => return None,
    };
    (!value.is_empty()).then_some(value)
}

fn parse_store(
    root: &SyntaxNode,
    name: &SyntaxNode,
    options: Option<&SyntaxNode>,
    file_path: &str,
    line_index: &LineIndex,
) -> Option<AdminStore> {
    let mut store = AdminStore {
        name: javascript_string_constant(name)?,
        file_path: file_path.to_owned(),
        line: node_line(name, line_index),
        ..Default::default()
    };
    if name.kind() == jssyntax::JS_IDENTIFIER {
        store.name_constant = jsquery::identifier_text(name).unwrap_or_default();
    }
    let Some(options) = options else {
        return Some(store);
    };
    if let Some(options) = store_options(root, options) {
        if let Some(state) = jsquery::property(&options, "state") {
            store.state_type = vue_method_declared_return_type(&state);
        }
        store.members = parse_store_members(&options, file_path, line_index);
    } else if options.kind() == jssyntax::JS_IDENTIFIER {
        store.factory_name = jsquery::identifier_text(options).unwrap_or_default();
        if let Some(import_path) = jsquery::import_path(root, &store.factory_name)
            && !import_path.is_empty()
        {
            store.factory_path = resolve_import_path(file_path, &import_path);
        }
    }
    Some(store)
}

/// Whether `object` has the shape of Pinia store options that carry their
/// own id. No component option has these names.
fn is_store_object(object: &SyntaxNode) -> bool {
    let has = |name| jsquery::property(object, name).is_some();
    has("id") && has("state") && (has("actions") || has("getters"))
}

/// Stores a file only exports, for another file to register.
fn append_exported_stores(
    root: &SyntaxNode,
    exports: &[SyntaxNode],
    file_path: &str,
    line_index: &LineIndex,
    stores: &mut Vec<AdminStore>,
) {
    for export in exports {
        let Some(options) = jsquery::export_default_expression(export)
            .and_then(|expression| store_options(root, &expression))
            .filter(is_store_object)
        else {
            continue;
        };
        if let Some(name) = jsquery::property(&options, "id")
            .and_then(|property| jsquery::property_value(&property))
            && let Some(store) = parse_store(root, &name, Some(&options), file_path, line_index)
            && stores.iter().all(|known| known.name != store.name)
        {
            stores.push(store);
        }
    }
}

/// The name and options of the Pinia store whose options surround `node`.
pub fn enclosing_javascript_store(node: &SyntaxNode) -> Option<(String, SyntaxNode)> {
    node.ancestors()
        .filter(|ancestor| ancestor.kind() == jssyntax::JS_OBJECT)
        .find_map(|object| {
            if is_store_object(&object) {
                let id = jsquery::property_value(&jsquery::property(&object, "id")?)?;
                return Some((javascript_string_constant(&id)?, object));
            }
            let call = object
                .ancestors()
                .skip(1)
                .find(|ancestor| ancestor.kind() != jssyntax::JS_ARGUMENT)?
                .parent()
                .filter(|parent| parent.kind() == jssyntax::JS_CALL_EXPRESSION)?;
            if !is_store_register_call(&jsquery::call_name(&call)?) {
                return None;
            }
            let first = jsquery::argument_expression(&call, 0)?;
            let id = if first == object {
                jsquery::property_value(&jsquery::property(&object, "id")?)?
            } else {
                first
            };
            Some((javascript_string_constant(&id)?, object))
        })
}

pub fn parse_admin_store_factory(
    root: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
) -> Option<AdminStoreFactory> {
    let exports = jsquery::export_defaults(root);
    parse_admin_store_factory_from_exports(root, &exports, file_path, line_index)
}

fn parse_admin_store_factory_from_exports(
    root: &SyntaxNode,
    exports: &[SyntaxNode],
    file_path: &str,
    line_index: &LineIndex,
) -> Option<AdminStoreFactory> {
    for export in exports {
        let Some(function) = jsquery::export_default_expression(export) else {
            continue;
        };
        if function.kind() != jssyntax::JS_FUNCTION
            && function.kind() != jssyntax::JS_ARROW_FUNCTION
        {
            continue;
        }
        let Some(returned) = returned_setup_object(&function) else {
            continue;
        };
        return Some(AdminStoreFactory {
            file_path: file_path.to_owned(),
            state_type: setup_store_state_type(root, &returned),
            members: parse_setup_store_members(root, &returned, file_path, line_index),
        });
    }
    None
}

pub fn returned_setup_object(function: &SyntaxNode) -> Option<SyntaxNode> {
    let mut arrow_fallback = None;
    let text = function.text_string();
    let function_start = u32::from(function.text_range().start());
    for object in jsquery::nodes(function, &[jssyntax::JS_OBJECT]) {
        if closest_javascript_function(&object).as_ref() != Some(function) {
            continue;
        }
        let start =
            u32::from(object.range_trimmed_trivia().start()).wrapping_sub(function_start) as usize;
        let Some(before) = text.get(..start) else {
            continue;
        };
        if before.trim().ends_with("return") {
            return Some(object);
        }
        if function.kind() == jssyntax::JS_ARROW_FUNCTION && arrow_fallback.is_none() {
            arrow_fallback = Some(object);
        }
    }
    arrow_fallback
}

pub fn closest_javascript_function(node: &SyntaxNode) -> Option<SyntaxNode> {
    node.ancestors().skip(1).find(|current| {
        matches!(
            current.kind(),
            jssyntax::JS_FUNCTION | jssyntax::JS_ARROW_FUNCTION | jssyntax::JS_METHOD
        )
    })
}

#[derive(Clone, Debug)]
pub struct SetupBinding {
    pub kind: AdminStoreMemberKind,
    pub line: u32,
    pub value_type: String,
    pub object: Option<SyntaxNode>,
}

pub fn parse_setup_store_members(
    root: &SyntaxNode,
    returned: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
) -> Vec<AdminStoreMember> {
    let bindings = setup_bindings(root, line_index);
    let mut members: Vec<AdminStoreMember> = Vec::new();
    let mut positions: HashMap<String, usize> = HashMap::new();
    let mut add = |member: AdminStoreMember| {
        if member.name.is_empty() {
            return;
        }
        if let Some(&position) = positions.get(&member.name) {
            members[position] = member;
            return;
        }
        positions.insert(member.name.clone(), members.len());
        members.push(member);
    };
    for property in jsquery::properties(returned) {
        if property.text_string().trim_start().starts_with("...") {
            // `...state` or `...toRefs(state)`.
            let Some(object) = jsquery::nodes(&property, &[jssyntax::JS_IDENTIFIER])
                .iter()
                .filter_map(jsquery::identifier_text)
                .find_map(|name| bindings.get(&name)?.object.as_ref())
            else {
                continue;
            };
            for state_property in jsquery::properties(object) {
                add(AdminStoreMember {
                    name: jsquery::property_name(&state_property).unwrap_or_default(),
                    kind: AdminStoreMemberKind::State,
                    type_: vue_property_value_type(&state_property, &HashMap::new()),
                    file_path: file_path.to_owned(),
                    line: node_line(&state_property, line_index),
                    ..Default::default()
                });
            }
            continue;
        }
        let name = jsquery::property_name(&property).unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let mut binding_name = name.clone();
        if let Some(value) = jsquery::property_value(&property)
            && value.kind() == jssyntax::JS_IDENTIFIER
        {
            binding_name = jsquery::identifier_text(&value).unwrap_or_default();
        }
        let mut member = AdminStoreMember {
            name,
            kind: AdminStoreMemberKind::State,
            file_path: file_path.to_owned(),
            line: node_line(&property, line_index),
            ..Default::default()
        };
        if property.kind() == jssyntax::JS_METHOD {
            member.kind = AdminStoreMemberKind::Action;
        }
        if let Some(binding) = bindings.get(&binding_name) {
            member.kind = binding.kind;
            member.line = binding.line;
            member.type_ = binding.value_type.clone();
        }
        add(member);
    }
    members
}

/// The annotation of the constant a setup store spreads into its result.
fn setup_store_state_type(root: &SyntaxNode, returned: &SyntaxNode) -> String {
    jsquery::properties(returned)
        .iter()
        .filter(|property| property.text_string().trim_start().starts_with("..."))
        .flat_map(|property| jsquery::nodes(property, &[jssyntax::JS_IDENTIFIER]))
        .filter_map(|identifier| {
            let name = jsquery::identifier_text(&identifier)?;
            Some(visible_javascript_constant(&identifier, &name, root, None)?.0)
        })
        .map(|binding| binding.declared_type)
        .find(|declared| !declared.is_empty())
        .unwrap_or_default()
}

pub fn setup_bindings(root: &SyntaxNode, line_index: &LineIndex) -> HashMap<String, SetupBinding> {
    let mut bindings = HashMap::new();
    for function in jsquery::nodes(root, &[jssyntax::JS_FUNCTION]) {
        let Some(name_node) = first_direct_identifier(&function) else {
            continue;
        };
        let name = jsquery::identifier_text(&name_node).unwrap_or_default();
        bindings.insert(
            name,
            SetupBinding {
                kind: AdminStoreMemberKind::Action,
                line: node_line(&name_node, line_index),
                value_type: vue_method_signature(&function, &HashMap::new()),
                object: None,
            },
        );
    }
    for declaration in jsquery::nodes(root, &[jssyntax::JS_VARIABLE_DECLARATION]) {
        let Some(name_node) = first_direct_identifier(&declaration) else {
            continue;
        };
        let name = jsquery::identifier_text(&name_node).unwrap_or_default();
        let text = compact_javascript_text(&declaration.text_string());
        let kind = if text.contains("=computed(") || text.contains("=computed<") {
            AdminStoreMemberKind::Getter
        } else if text.contains("=>") || text.contains("=function") {
            AdminStoreMemberKind::Action
        } else {
            AdminStoreMemberKind::State
        };
        bindings.insert(
            name,
            SetupBinding {
                kind,
                line: node_line(&name_node, line_index),
                value_type: setup_store_binding_type(&declaration, kind),
                object: first_object(&declaration),
            },
        );
    }
    bindings
}

pub fn setup_store_binding_type(declaration: &SyntaxNode, kind: AdminStoreMemberKind) -> String {
    let full = declaration.text_string();
    let text = full.trim();
    let Some(equals) = text.find('=') else {
        return String::new();
    };
    let left = text[..equals].trim();
    if let Some(colon) = left.rfind(':') {
        let declared = left[colon + 1..].trim();
        if !declared.is_empty() {
            return declared.to_owned();
        }
    }
    let right = trim_vue_source_expression(&text[equals + 1..]);
    for wrapper in ["ref", "shallowRef", "computed", "reactive"] {
        let compact = right.trim();
        if !compact.starts_with(wrapper) || !compact[wrapper.len()..].starts_with('<') {
            continue;
        }
        let open = wrapper.len();
        if let Some(close) = matching_slot_delimiter(compact, open, b'<', b'>')
            && close > open
        {
            return compact[open + 1..close].trim().to_owned();
        }
    }
    if kind == AdminStoreMemberKind::Action
        && let Some((parameters, return_type)) = vue_method_header(&right)
    {
        let return_type = if return_type.is_empty() {
            "unknown".to_owned()
        } else {
            return_type
        };
        return format!("({parameters}) => {return_type}");
    }
    if let Some(open) = right.find('(') {
        let name = right[..open].trim();
        if (name == "ref" || name == "shallowRef" || name == "reactive")
            && let Some(close) = matching_slot_delimiter(&right, open, b'(', b')')
            && close > open
        {
            return vue_expression_text_type(right[open + 1..close].trim(), &HashMap::new());
        }
        if name == "computed"
            && let Some(arrow) = right[open + 1..].find("=>")
        {
            let body = right[open + 1 + arrow + 2..].trim();
            let body = body.strip_suffix(')').unwrap_or(body);
            return vue_expression_text_type(body, &HashMap::new());
        }
    }
    vue_expression_text_type(&right, &HashMap::new())
}

pub fn first_direct_identifier(node: &SyntaxNode) -> Option<SyntaxNode> {
    let mut child = node
        .children()
        .find(|child| child.kind() == jssyntax::JS_IDENTIFIER)?;
    // Type annotations wrap the declared identifier together with its type
    // (`state: ContextState`); follow the leading identifier node.
    loop {
        match child
            .children()
            .find(|candidate| candidate.kind() == jssyntax::JS_IDENTIFIER)
        {
            Some(nested) => child = nested,
            None => return Some(child),
        }
    }
}

pub fn compact_javascript_text(value: &str) -> String {
    value.split_whitespace().collect()
}

pub fn merge_store_members(
    base: &[AdminStoreMember],
    overlay: &[AdminStoreMember],
) -> Vec<AdminStoreMember> {
    let mut result = base.to_vec();
    let mut positions: HashMap<String, usize> = HashMap::with_capacity(result.len());
    for (index, member) in result.iter().enumerate() {
        positions.insert(member.name.clone(), index);
    }
    for member in overlay {
        if let Some(&index) = positions.get(&member.name) {
            result[index] = member.clone();
        } else {
            positions.insert(member.name.clone(), result.len());
            result.push(member.clone());
        }
    }
    result
}

pub fn parse_store_members(
    options: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
) -> Vec<AdminStoreMember> {
    let sections = [
        ("state", AdminStoreMemberKind::State),
        ("getters", AdminStoreMemberKind::Getter),
        ("actions", AdminStoreMemberKind::Action),
    ];
    let mut members = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut known: HashMap<String, String> = HashMap::new();
    for (section, kind) in sections {
        let Some(object) =
            jsquery::property(options, section).and_then(|property| first_object(&property))
        else {
            continue;
        };
        for member_property in jsquery::properties(&object) {
            let name = jsquery::property_name(&member_property).unwrap_or_default();
            let key = format!("{}\x00{}", kind.as_str(), name);
            if name.is_empty() || seen.contains(&key) {
                continue;
            }
            seen.insert(key);
            let member_type = match kind {
                AdminStoreMemberKind::State => vue_property_value_type(&member_property, &known),
                AdminStoreMemberKind::Getter => vue_method_return_type(&member_property, &known),
                _ => vue_method_signature(&member_property, &known),
            };
            if !member_type.is_empty() {
                known.insert(name.clone(), member_type.clone());
            }
            let source_expression =
                if kind == AdminStoreMemberKind::Getter && member_type.is_empty() {
                    getter_source_expression(&member_property)
                } else {
                    String::new()
                };
            members.push(AdminStoreMember {
                source_expression,
                name,
                kind,
                type_: member_type,
                open_runtime_shape: kind == AdminStoreMemberKind::State
                    && vue_property_has_inferred_object_shape(&member_property),
                file_path: file_path.to_owned(),
                line: node_line(&member_property, line_index),
            });
        }
    }
    if let Some(actions) = jsquery::property(options, "actions") {
        type_state_from_actions(&actions, &mut members, line_index);
    }
    members
}

/// The return value of a getter with the state parameter as `this`.
fn getter_source_expression(getter: &SyntaxNode) -> String {
    let expression = vue_method_return_expression(getter);
    let root = leading_javascript_identifier(&expression);
    let function = jsquery::property_value(getter)
        .filter(|value| {
            matches!(
                value.kind(),
                jssyntax::JS_ARROW_FUNCTION | jssyntax::JS_FUNCTION
            )
        })
        .unwrap_or_else(|| getter.clone());
    match javascript_function_parameter(&function, &root) {
        Some((0, state)) if state.source_name.is_empty() => {
            format!("this{}", &expression[root.len()..])
        }
        _ if root == "this" => expression,
        _ => String::new(),
    }
}

/// State that starts as `null` or an untyped `{}` has the type of the
/// parameter an action writes to it: `setOrder(order: Order) { this.order = order; }`.
fn type_state_from_actions(
    actions: &SyntaxNode,
    members: &mut [AdminStoreMember],
    line_index: &LineIndex,
) {
    let Some(actions) = jsquery::property_value(actions) else {
        return;
    };
    for action in jsquery::properties(&actions) {
        let function = jsquery::property_value(&action)
            .filter(|value| {
                matches!(
                    value.kind(),
                    jssyntax::JS_ARROW_FUNCTION | jssyntax::JS_FUNCTION
                )
            })
            .unwrap_or_else(|| action.clone());
        for assignment in parse_component_assignments(&action, line_index) {
            let Some(member) = members.iter_mut().find(|member| {
                member.kind == AdminStoreMemberKind::State && member.name == assignment.target
            }) else {
                continue;
            };
            if !is_weak_vue_flow_seed(&member.type_) {
                continue;
            }
            if let Some((_, parameter)) =
                javascript_function_parameter(&function, &assignment.expression)
                && parameter.source_name.is_empty()
                && !is_weak_vue_flow_seed(&parameter.declared_type)
            {
                let initial = if member.type_ == "null" { "null" } else { "" };
                member.type_ = merge_vue_types(&[&parameter.declared_type, initial]);
            }
        }
    }
}

pub fn preferred_services(values: &[AdminService]) -> Vec<AdminService> {
    prefer_runtime_definitions(values, |value| &value.file_path)
}

pub fn preferred_stores(values: &[AdminStore]) -> Vec<AdminStore> {
    prefer_runtime_definitions(values, |value| &value.file_path)
}

/// Drops test-only definitions when a production definition exists and
/// orders the rest by file path.
pub fn prefer_runtime_definitions<T: Clone>(
    values: &[T],
    file_path: impl Fn(&T) -> &str,
) -> Vec<T> {
    if values.len() < 2 {
        return values.to_vec();
    }
    let has_production = values
        .iter()
        .any(|value| !is_admin_test_path(file_path(value)));
    let mut result: Vec<T> = values
        .iter()
        .filter(|value| !(has_production && is_admin_test_path(file_path(value))))
        .cloned()
        .collect();
    result.sort_by(|left, right| file_path(left).cmp(file_path(right)));
    result
}

pub fn is_admin_test_path(file_path: &str) -> bool {
    let base = file_path.to_lowercase();
    base.contains(".spec.")
        || base.contains(".test.")
        || base
            .split(['/', '\\'])
            .any(|segment| segment == "__tests__" || segment.ends_with(".spec"))
}

/// The string a top-level `const NAME = '…'` of the file holds.
fn constant_string_value(root: &SyntaxNode, identifier: &str) -> Option<String> {
    jsquery::nodes(root, &[jssyntax::JS_VARIABLE_DECLARATION])
        .into_iter()
        .find(|declaration| {
            declaration
                .children()
                .find(|child| child.kind() == jssyntax::JS_IDENTIFIER)
                .and_then(|name| jsquery::identifier_text(&name))
                .is_some_and(|name| name == identifier)
        })
        .and_then(|declaration| {
            declaration
                .children()
                .find(|child| child.kind() == jssyntax::JS_STRING)
        })
        .map(|string| jsquery::string_value(&string))
        .filter(|value| !value.is_empty())
}
