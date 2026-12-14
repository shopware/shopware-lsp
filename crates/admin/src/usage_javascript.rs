//! JavaScript usage extraction.

use crate::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PrivilegeAncestor {
    None,
    Privilege,
    Dependencies,
}

struct StringContext<'a> {
    call_info: Option<&'a CallInfo>,
    is_arg0: bool,
    nearest_prop_name: Option<String>,
    has_inject: bool,
    privilege_ancestor: PrivilegeAncestor,
    dependencies_call_ok: bool,
    has_redirect: bool,
    has_navigation: bool,
    has_settings_item: bool,
}

impl<'a> StringContext<'a> {
    fn of(literal: &SyntaxNode, analysis: &'a JavaScriptDocumentAnalysis) -> Self {
        let mut call_info = None;
        let mut is_arg0 = false;
        let mut pending_arg: Option<SyntaxNode> = None;
        let mut nearest_prop_name = None;
        let mut has_inject = false;
        let mut privilege_ancestor = PrivilegeAncestor::None;
        let mut dependencies_call_ok = false;
        let mut has_redirect = false;
        let mut has_navigation = false;
        let mut has_settings_item = false;

        for current in literal.ancestors() {
            let kind = current.kind();
            if call_info.is_none() {
                if kind == jssyntax::JS_ARGUMENT {
                    pending_arg = Some(current.clone());
                } else if kind == jssyntax::JS_CALL_EXPRESSION {
                    call_info = analysis.call_info(&current);
                    if let Some(arg) = pending_arg.take()
                        && let Some(list) = arg.parent()
                        && list.kind() == jssyntax::JS_ARGUMENT_LIST
                        && list.parent().as_ref() == Some(&current)
                    {
                        is_arg0 = list
                            .children()
                            .find(|child| child.kind() == jssyntax::JS_ARGUMENT)
                            == Some(arg);
                    }
                }
            }
            if kind == jssyntax::JS_PROPERTY
                && let Some(name) = jsquery::property_name(&current)
            {
                if nearest_prop_name.is_none() {
                    nearest_prop_name = Some(name.clone());
                }
                match name.as_str() {
                    "inject" => has_inject = true,
                    "privilege" if privilege_ancestor == PrivilegeAncestor::None => {
                        privilege_ancestor = PrivilegeAncestor::Privilege;
                    }
                    "dependencies" if privilege_ancestor == PrivilegeAncestor::None => {
                        privilege_ancestor = PrivilegeAncestor::Dependencies;
                        dependencies_call_ok = jsquery::call_at(&current)
                            .and_then(|call| analysis.call_info(&call))
                            .is_some_and(|info| {
                                info.method.as_deref() == Some("addPrivilegeMappingEntry")
                                    && info
                                        .name
                                        .as_deref()
                                        .is_some_and(|n| n.ends_with(".addPrivilegeMappingEntry"))
                            });
                    }
                    "redirect" => has_redirect = true,
                    "navigation" => has_navigation = true,
                    "settingsItem" => has_settings_item = true,
                    _ => {}
                }
            }
        }

        Self {
            call_info,
            is_arg0,
            nearest_prop_name,
            has_inject,
            privilege_ancestor,
            dependencies_call_ok,
            has_redirect,
            has_navigation,
            has_settings_item,
        }
    }

    fn call_name(&self) -> Option<&str> {
        self.call_info.and_then(|info| info.name.as_deref())
    }

    fn call_method(&self) -> Option<&str> {
        self.call_info.and_then(|info| info.method.as_deref())
    }

    fn is_service_reference(&self) -> bool {
        (self.is_arg0
            && matches!(
                self.call_name(),
                Some(
                    "Shopware.Service"
                        | "Service"
                        | "Application.addServiceProviderMiddleware"
                        | "Shopware.Application.addServiceProviderMiddleware"
                        | "Application.addServiceProviderDecorator"
                        | "Shopware.Application.addServiceProviderDecorator"
                )
            ))
            || self.has_inject
    }

    fn is_store_reference(&self) -> bool {
        self.is_arg0
            && matches!(
                self.call_name(),
                Some(
                    "Shopware.Store.get"
                        | "Store.get"
                        | "Shopware.Store.unregister"
                        | "Store.unregister"
                )
            )
    }

    fn is_privilege_reference(&self) -> bool {
        if self.is_arg0
            && let Some(call_name) = self.call_name()
            && (call_name == "acl.can"
                || call_name.ends_with(".acl.can")
                || call_name.ends_with("Service('acl').can")
                || call_name.ends_with("Service(\"acl\").can")
                || call_name.ends_with("Service('privileges').getPrivileges")
                || call_name.ends_with("Service(\"privileges\").getPrivileges"))
        {
            return true;
        }
        match self.privilege_ancestor {
            PrivilegeAncestor::Privilege => true,
            PrivilegeAncestor::Dependencies => self.dependencies_call_ok,
            PrivilegeAncestor::None => false,
        }
    }

    fn registry_reference_kind(&self) -> Option<AdminSymbolKind> {
        if !self.is_arg0 {
            return None;
        }
        match self.call_name()? {
            "Shopware.Component.getComponentRegistry().get"
            | "Component.getComponentRegistry().get"
            | "Shopware.Component.getComponentRegistry().has"
            | "Component.getComponentRegistry().has" => Some(AdminSymbolKind::Component),
            "Shopware.Module.getModuleRegistry().get"
            | "Module.getModuleRegistry().get"
            | "Shopware.Module.getModuleRegistry().has"
            | "Module.getModuleRegistry().has" => Some(AdminSymbolKind::Module),
            "Shopware.Directive.getByName" | "Directive.getByName" => {
                Some(AdminSymbolKind::Directive)
            }
            "Shopware.Filter.getByName" | "Filter.getByName" => Some(AdminSymbolKind::Filter),
            _ => None,
        }
    }

    fn is_module_route_reference(&self) -> bool {
        match self.nearest_prop_name.as_deref() {
            Some("parentPath") => true,
            Some("name") => {
                matches!(
                    self.call_name(),
                    Some(
                        "router.push"
                            | "this.$router.push"
                            | "$router.push"
                            | "router.replace"
                            | "this.$router.replace"
                            | "$router.replace"
                            | "router.resolve"
                            | "this.$router.resolve"
                            | "$router.resolve"
                    )
                ) || self.has_redirect
            }
            Some("path") => self.has_navigation,
            Some("to") => self.has_settings_item,
            _ => false,
        }
    }
}

pub(crate) fn parse_admin_javascript_usages(
    root: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
) -> Vec<AdminUsageSet> {
    let analysis = JavaScriptDocumentAnalysis::new(root);
    parse_admin_javascript_usages_with_analysis(
        root,
        None,
        file_path,
        line_index,
        &analysis,
        None,
        &HashMap::new(),
    )
}

pub(crate) fn parse_admin_javascript_usages_with_analysis(
    root: &SyntaxNode,
    source: Option<&str>,
    file_path: &str,
    line_index: &LineIndex,
    analysis: &JavaScriptDocumentAnalysis,
    default_definition: Option<&ComponentDefinition>,
    preparsed_objects: &HashMap<TextRange, &ComponentDefinition>,
) -> Vec<AdminUsageSet> {
    let mut collector = AdminUsageCollector::new(file_path, line_index);
    let component_objects = component_usage_objects(analysis);
    for object in &component_objects {
        if object.events {
            collect_component_event_object_usages(
                &object.node,
                file_path,
                analysis,
                &mut collector,
            );
        }
    }
    for object in &component_objects {
        let range = object.node.range_trimmed_trivia();
        collect_component_member_object_usages(
            &object.node,
            file_path,
            analysis,
            preparsed_objects.get(&range).copied(),
            &mut collector,
        );
    }

    let may_have_event_bus = source.is_none_or(|s| s.contains("EventBus"));
    for literal in analysis.nodes_of_kind(jssyntax::JS_STRING) {
        if literal
            .parent()
            .is_some_and(|parent| parent.kind() == jssyntax::JS_IMPORT_STATEMENT)
        {
            continue;
        }
        let context = StringContext::of(literal, analysis);
        if context.is_arg0
            && may_have_event_bus
            && let Some((_, event_name)) = analysis.shopware_event_bus_event_at(literal)
            && !event_name.is_empty()
        {
            collector.add_js_string(AdminSymbolKind::EventBusEvent, "", Some(literal), false);
        }
        let call_method = context.call_method();
        if matches!(
            call_method,
            Some(
                "getCmsElementConfigByName"
                    | "getCmsBlockConfigByName"
                    | "registerCmsElement"
                    | "registerCmsBlock"
            )
        ) && let Some(reference) = javascript_cms_reference_at(literal)
        {
            collector.add_js_string(
                reference.target.kind,
                "",
                Some(literal),
                reference.operation == "register",
            );
        }
        if let Some(kind) = context.registry_reference_kind() {
            collector.add_js_string(kind, "", Some(literal), false);
        }
        if context.is_service_reference() {
            collector.add_js_string(AdminSymbolKind::Service, "", Some(literal), false);
        } else if context.is_store_reference() {
            collector.add_js_string(AdminSymbolKind::Store, "", Some(literal), false);
        } else if context.is_privilege_reference() {
            collector.add_js_string(AdminSymbolKind::Privilege, "", Some(literal), false);
        } else if context.is_arg0
            && matches!(
                context.call_name(),
                Some("Mixin.getByName" | "Shopware.Mixin.getByName")
            )
        {
            collector.add_js_string(AdminSymbolKind::Mixin, "", Some(literal), false);
        } else if context.is_arg0
            && matches!(
                context.call_name(),
                Some("Directive.getByName" | "Shopware.Directive.getByName")
            )
        {
            collector.add_js_string(AdminSymbolKind::Directive, "", Some(literal), false);
        } else if context.is_arg0
            && matches!(
                context.call_name(),
                Some("Filter.getByName" | "Shopware.Filter.getByName")
            )
        {
            collector.add_js_string(AdminSymbolKind::Filter, "", Some(literal), false);
        }
        if context.is_module_route_reference() {
            collector.add_js_string(AdminSymbolKind::ModuleRoute, "", Some(literal), false);
        }
        if matches!(call_method, Some("registerCmsElement" | "registerCmsBlock"))
            && matches!(
                context.nearest_prop_name.as_deref(),
                Some("component" | "configComponent" | "previewComponent")
            )
            && let Some(target) = javascript_cms_component_reference_at(literal)
        {
            collector.add_js_string(target.kind, &target.owner, Some(literal), false);
        }
        if context.nearest_prop_name.as_deref() == Some("component")
            && matches!(
                context.call_name(),
                Some("Module.register" | "Shopware.Module.register")
            )
        {
            collector.add_js_string(AdminSymbolKind::Component, "", Some(literal), false);
        }
    }

    for call_info in analysis.call_infos() {
        let call = &call_info.node;
        let name = call_info.name.as_deref().unwrap_or("");
        let method = call_info.method.as_deref().unwrap_or("");
        let argument = |index| jsquery::string_argument(call, index);
        match name {
            "Component.register" | "Shopware.Component.register" => {
                collector.add_js_string(AdminSymbolKind::Component, "", argument(0).as_ref(), true);
            }
            "Component.extend" | "Shopware.Component.extend" => {
                collector.add_js_string(AdminSymbolKind::Component, "", argument(0).as_ref(), true);
                collector.add_js_string(
                    AdminSymbolKind::Component,
                    "",
                    argument(1).as_ref(),
                    false,
                );
            }
            "Component.override" | "Shopware.Component.override" => {
                collector.add_js_string(
                    AdminSymbolKind::Component,
                    "",
                    argument(0).as_ref(),
                    false,
                );
            }
            "Mixin.register" | "Shopware.Mixin.register" => {
                collector.add_js_string(AdminSymbolKind::Mixin, "", argument(0).as_ref(), true);
            }
            "Directive.register" | "Shopware.Directive.register" => {
                collector.add_js_string(AdminSymbolKind::Directive, "", argument(0).as_ref(), true);
            }
            "Filter.register" | "Shopware.Filter.register" => {
                collector.add_js_string(AdminSymbolKind::Filter, "", argument(0).as_ref(), true);
            }
            "Module.register" | "Shopware.Module.register" => {
                collector.add_js_string(AdminSymbolKind::Module, "", argument(0).as_ref(), true);
            }
            "Shopware.Store.register" | "Store.register" => {
                collector.add_store_declaration(call);
            }
            _ => {}
        }
        if method == "addServiceProvider" {
            collector.add_js_string(AdminSymbolKind::Service, "", argument(0).as_ref(), true);
        }
        if method == "register" {
            let has_service_call = match source.and_then(|s| {
                let range = call.text_range();
                s.get(usize::from(range.start())..usize::from(range.end()))
            }) {
                Some(slice) => slice.contains("Service()"),
                None => call.text_string().contains("Service()"),
            };
            if has_service_call {
                collector.add_js_string(AdminSymbolKind::Service, "", argument(0).as_ref(), true);
            }
        }
    }

    let may_have_container = source.is_none_or(|s| s.contains("getContainer"));
    let may_have_store = source.is_none_or(|s| s.contains("Store"));
    let members = analysis.nodes_of_kind(jssyntax::JS_MEMBER_EXPRESSION);
    if may_have_container || may_have_store {
        let application_container_aliases = if may_have_container {
            application_container_const_alias_names(root, Some(analysis))
        } else {
            HashSet::new()
        };
        for member in members {
            let container = if may_have_container
                && potential_application_container_member(member, &application_container_aliases)
            {
                analysis.application_container_member(member)
            } else {
                None
            };
            if let Some((container_name, member_name)) = container
                && container_name == "service"
                && !member_name.is_empty()
            {
                collector.add_node(
                    AdminSymbolKind::Service,
                    "",
                    &member_name,
                    last_js_identifier(member).as_ref(),
                    false,
                );
                continue;
            }
            if !may_have_store {
                continue;
            }
            let Some(store_member) = jsquery::store_member(member) else {
                continue;
            };
            if store_member.member.is_empty() {
                continue;
            }
            collector.add_node(
                AdminSymbolKind::StoreMember,
                &store_member.store,
                &store_member.member,
                last_js_identifier(member).as_ref(),
                false,
            );
        }
    }

    let owned_definition;
    let definition = match default_definition {
        Some(definition) => definition,
        None => {
            owned_definition = parse_component_definition_with_line_index(root, line_index);
            &owned_definition
        }
    };
    if !definition.injected.is_empty() {
        let injected: HashSet<&str> = definition.injected.iter().map(String::as_str).collect();
        for member in members {
            let Some(name) = jsquery::this_member(member) else {
                continue;
            };
            if !injected.contains(name.as_str()) {
                continue;
            }
            collector.add_node(
                AdminSymbolKind::Service,
                "",
                &name,
                jsquery::this_member_name_node(member).as_ref(),
                false,
            );
        }
    }
    collector.values()
}

/// Administration symbol occurrences of a live JavaScript/TypeScript CST,
/// without touching the persistent index.
pub fn collect_javascript_usages(
    root: &SyntaxNode,
    file_path: &str,
    line_index: &LineIndex,
) -> Vec<AdminUsageSet> {
    parse_admin_javascript_usages(root, file_path, line_index)
}

pub(crate) struct ComponentUsageObject {
    pub(crate) node: SyntaxNode,
    pub(crate) events: bool,
}

pub(crate) fn component_usage_objects(
    analysis: &JavaScriptDocumentAnalysis,
) -> Vec<ComponentUsageObject> {
    let mut seen: HashMap<TextRange, usize> = HashMap::new();
    let mut objects: Vec<ComponentUsageObject> = Vec::new();
    let mut add_object = |object: Option<SyntaxNode>, events: bool| {
        let Some(object) = object else {
            return;
        };
        let range = object.range_trimmed_trivia();
        if let Some(&position) = seen.get(&range) {
            objects[position].events = objects[position].events || events;
            return;
        }
        seen.insert(range, objects.len());
        objects.push(ComponentUsageObject {
            node: object,
            events,
        });
    };
    for export in analysis.nodes_of_kind(jssyntax::JS_EXPORT_DEFAULT) {
        add_object(
            jsquery::export_default_expression(export)
                .and_then(|expression| component_definition_object(&expression)),
            true,
        );
    }
    for call_info in analysis.call_infos() {
        let Some(call_name) = call_info.name.as_deref() else {
            continue;
        };
        if !matches!(
            call_name,
            "Component.register"
                | "Shopware.Component.register"
                | "Component.extend"
                | "Shopware.Component.extend"
                | "Component.override"
                | "Shopware.Component.override"
                | "Mixin.register"
                | "Shopware.Mixin.register"
        ) {
            continue;
        }
        let argument = if call_name.ends_with(".extend") { 2 } else { 1 };
        add_object(
            jsquery::argument_expression(&call_info.node, argument)
                .and_then(|expression| component_definition_object(&expression)),
            call_name != "Mixin.register" && call_name != "Shopware.Mixin.register",
        );
    }
    objects
}

pub(crate) fn collect_component_member_object_usages(
    object: &SyntaxNode,
    file_path: &str,
    analysis: &JavaScriptDocumentAnalysis,
    preparsed: Option<&ComponentDefinition>,
    collector: &mut AdminUsageCollector<'_>,
) {
    let mut definition = match preparsed {
        Some(existing) => existing.clone(),
        None => {
            let mut parsed = ComponentDefinition {
                file_path: file_path.to_owned(),
                ..Default::default()
            };
            parse_definition_object(object, &mut parsed, collector.line_index);
            parsed
        }
    };
    set_definition_file_path(&mut definition, file_path);
    let component = VueComponent {
        definition_path: file_path.to_owned(),
        props: definition.props.clone(),
        injected: definition.injected.clone(),
        members: definition.members.clone(),
        local_directives: definition.local_directives.clone(),
        ..Default::default()
    };
    for directive in &definition.local_directives {
        let style = if directive.shorthand {
            AdminNameStyle::Shorthand
        } else if !directive.quoted {
            AdminNameStyle::Camel
        } else {
            AdminNameStyle::Exact
        };
        collector.add_source_range(
            AdminSymbolKind::Directive,
            &directive.file_path,
            &directive.name,
            &directive.name_range,
            style,
        );
    }
    for member in &definition.members {
        if !member.renameable() {
            continue;
        }
        let style = if member.shorthand {
            AdminNameStyle::Shorthand
        } else {
            AdminNameStyle::Exact
        };
        collector.add_source_range(
            AdminSymbolKind::ComponentMember,
            &member.source_identity(),
            &member.name,
            &member.name_range,
            style,
        );
    }
    let props: HashSet<&str> = component
        .props
        .iter()
        .map(|prop| prop.name.as_str())
        .collect();
    let injected: HashSet<&str> = component.injected.iter().map(String::as_str).collect();
    let mut template_members: HashMap<String, VueComponentMember> = HashMap::new();
    for member in component.template_members() {
        template_members.insert(member.name.clone(), member);
    }
    let object_range = object.text_range();
    for expression in analysis.nodes_of_kind(jssyntax::JS_MEMBER_EXPRESSION) {
        if !object_range.contains_range(expression.text_range()) {
            continue;
        }
        let Some(name) = jsquery::this_member(expression) else {
            continue;
        };
        if name.is_empty() || props.contains(name.as_str()) || injected.contains(name.as_str()) {
            continue;
        }
        let owner = match template_members.get(&name) {
            Some(member) if member.renameable() => member.source_identity(),
            _ => String::new(),
        };
        collector.add_node(
            AdminSymbolKind::ComponentMember,
            &owner,
            &name,
            jsquery::this_member_name_node(expression).as_ref(),
            false,
        );
    }
}

pub(crate) fn collect_component_event_object_usages(
    object: &SyntaxNode,
    file_path: &str,
    analysis: &JavaScriptDocumentAnalysis,
    collector: &mut AdminUsageCollector<'_>,
) {
    let property_value = |name: &str| {
        jsquery::property(object, name).and_then(|property| jsquery::property_value(&property))
    };
    let mut prop_names: HashSet<String> = HashSet::new();
    if let Some(props) = property_value("props") {
        if props.kind() == jssyntax::JS_ARRAY {
            for item in jsquery::array_items(&props) {
                if item.kind() != jssyntax::JS_STRING {
                    continue;
                }
                let name = jsquery::string_value(&item);
                if name.is_empty() {
                    continue;
                }
                prop_names.insert(name.clone());
                collector.add_named_js_node(
                    AdminSymbolKind::ComponentProp,
                    file_path,
                    &name,
                    Some(&item),
                    true,
                );
            }
        } else if props.kind() == jssyntax::JS_OBJECT {
            for property in jsquery::properties(&props) {
                let name = jsquery::property_name(&property).unwrap_or_default();
                if name.is_empty() {
                    continue;
                }
                prop_names.insert(name.clone());
                collector.add_named_js_node(
                    AdminSymbolKind::ComponentProp,
                    file_path,
                    &name,
                    jsquery::property_name_node(&property).as_ref(),
                    true,
                );
            }
        }
    }
    let object_range = object.text_range();
    if !prop_names.is_empty() {
        for member in analysis.nodes_of_kind(jssyntax::JS_MEMBER_EXPRESSION) {
            if !object_range.contains_range(member.text_range()) {
                continue;
            }
            let Some(name) = jsquery::this_member(member) else {
                continue;
            };
            if !prop_names.contains(&name) {
                continue;
            }
            collector.add_named_js_node(
                AdminSymbolKind::ComponentProp,
                file_path,
                &name,
                jsquery::this_member_name_node(member).as_ref(),
                false,
            );
        }
    }
    if let Some(emits) = property_value("emits") {
        if emits.kind() == jssyntax::JS_ARRAY {
            for item in jsquery::array_items(&emits) {
                if item.kind() != jssyntax::JS_STRING {
                    continue;
                }
                collector.add_named_js_node(
                    AdminSymbolKind::ComponentEvent,
                    file_path,
                    &canonical_event_name(&jsquery::string_value(&item)),
                    Some(&item),
                    true,
                );
            }
        } else if emits.kind() == jssyntax::JS_OBJECT {
            for property in jsquery::properties(&emits) {
                collector.add_named_js_node(
                    AdminSymbolKind::ComponentEvent,
                    file_path,
                    &canonical_event_name(&jsquery::property_name(&property).unwrap_or_default()),
                    jsquery::property_name_node(&property).as_ref(),
                    true,
                );
            }
        }
    }
    for call_info in analysis.call_infos() {
        if !object_range.contains_range(call_info.node.text_range()) {
            continue;
        }
        if !matches!(
            call_info.name.as_deref(),
            Some("this.$emit" | "$emit" | "emit" | "context.emit")
        ) {
            continue;
        }
        let Some(argument) = jsquery::argument_expression(&call_info.node, 0) else {
            continue;
        };
        if argument.kind() != jssyntax::JS_STRING {
            continue;
        }
        collector.add_named_js_node(
            AdminSymbolKind::ComponentEvent,
            file_path,
            &canonical_event_name(&jsquery::string_value(&argument)),
            Some(&argument),
            false,
        );
    }
}
