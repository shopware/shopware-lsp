//! Pure dynamic-component expression helpers.

use crate::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DynamicComponentNames {
    pub names: Vec<String>,
    pub found: bool,
    pub complete: bool,
}

pub fn twig_dynamic_component_uses_router_view(
    start_tag: &SyntaxNode,
    selector: &VueDynamicComponentSelector,
) -> bool {
    if selector.expression_range.is_empty() {
        return false;
    }
    let Some(path) = vue_static_template_expression(&selector.expression) else {
        return false;
    };
    if path.is_empty() || path.iter().any(|segment| segment.indexed || segment.called) {
        return false;
    }
    let root = start_tag
        .ancestors()
        .last()
        .unwrap_or_else(|| start_tag.clone());
    let Some(scope) =
        twig_scoped_slot_at_offset(&root, u32::from(selector.expression_range.start()))
    else {
        return false;
    };
    scope.component_name == "router-view" && router_view_component_path(&scope, &path)
}

pub fn router_view_component_path(
    scope: &TwigScopedSlot,
    path: &[VueStaticExpressionSegment],
) -> bool {
    for binding in &scope.bindings {
        if binding.whole_object {
            if path.len() == 2 && path[0].name == binding.local_name && path[1].name == "Component"
            {
                return true;
            }
            continue;
        }
        if path.len() == 1
            && binding.member_name == "Component"
            && path[0].name == binding.local_name
        {
            return true;
        }
    }
    false
}

pub fn cms_registry_kind_from_expression(expression: &str) -> Option<AdminCMSRegistrationKind> {
    if expression.contains("getCmsElementConfigByName(")
        || expression.contains("getCmsElementRegistry(")
        || expression.contains(".elementRegistry")
    {
        return Some(AdminCMSRegistrationKind::Element);
    }
    if expression.contains("getCmsBlockConfigByName(")
        || expression.contains("getCmsBlockRegistry(")
        || expression.contains(".blockRegistry")
    {
        return Some(AdminCMSRegistrationKind::Block);
    }
    None
}

pub fn member_value_type(member: &VueComponentMember) -> String {
    if member.kind == VueComponentMemberKind::Method {
        return vue_callable_return_type(&member.type_);
    }
    member.type_.clone()
}

pub fn dynamic_component_names_from_type(value: &str) -> DynamicComponentNames {
    let value = value.trim();
    if value.is_empty() {
        return DynamicComponentNames::default();
    }
    let mut result = DynamicComponentNames {
        found: true,
        complete: true,
        ..Default::default()
    };
    for alternative in split_admin_type_top_level(value, b'|') {
        let alternative = alternative.trim();
        let name = admin_type_string_literal(alternative);
        if !name.is_empty() {
            result.names = append_unique_dynamic_names(result.names, &[name]);
            continue;
        }
        match alternative {
            "null" | "undefined" | "false" | "never" => continue,
            _ => return DynamicComponentNames::default(),
        }
    }
    result
}

pub fn merge_dynamic_component_names(
    left: &DynamicComponentNames,
    right: &DynamicComponentNames,
) -> DynamicComponentNames {
    DynamicComponentNames {
        names: append_unique_dynamic_names(left.names.clone(), &right.names),
        found: left.found || right.found,
        complete: left.found && right.found && left.complete && right.complete,
    }
}

pub fn append_unique_dynamic_names(mut values: Vec<String>, additions: &[String]) -> Vec<String> {
    let mut seen: HashSet<String> = values.iter().cloned().collect();
    for addition in additions {
        if addition.is_empty() || seen.contains(addition) {
            continue;
        }
        seen.insert(addition.clone());
        values.push(addition.clone());
    }
    values
}
