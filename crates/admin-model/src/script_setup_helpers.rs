//! Pure script-setup default and overlay helpers.

use crate::*;

pub fn script_setup_prop_defaults(values: &[ScriptSetupPropDefault]) -> HashMap<String, String> {
    values
        .iter()
        .filter(|value| !value.name.is_empty() && !value.value.is_empty())
        .map(|value| (value.name.clone(), value.value.clone()))
        .collect()
}

pub fn apply_resolved_script_setup_defaults(
    props: &mut [VueComponentProp],
    defaults: &HashMap<String, String>,
) {
    for prop in props {
        if let Some(value) = defaults.get(&prop.name).filter(|value| !value.is_empty()) {
            prop.default = value.clone();
            prop.required = false;
        }
    }
}

pub fn apply_script_setup_prop_binding_members(
    base: &[VueComponentMember],
    props: &[VueComponentProp],
    bindings: &[ScriptSetupPropBinding],
    definition_path: &str,
) -> Vec<VueComponentMember> {
    let mut result = base.to_vec();
    let mut positions: HashMap<String, usize> = HashMap::with_capacity(result.len());
    for (index, member) in result.iter().enumerate() {
        positions.insert(member.name.clone(), index);
    }
    let props_by_name: HashMap<&str, &VueComponentProp> = props
        .iter()
        .map(|prop| (prop.name.as_str(), prop))
        .collect();
    for binding in bindings {
        let Some(prop) = props_by_name.get(binding.prop_name.as_str()) else {
            continue;
        };
        if binding.binding_name.is_empty() {
            continue;
        }
        let kind = if binding.binding_name == binding.prop_name {
            VueComponentMemberKind::Prop
        } else {
            VueComponentMemberKind::Data
        };
        let mut member = VueComponentMember {
            name: binding.binding_name.clone(),
            binding_name: binding.binding_name.clone(),
            kind,
            type_: prop.type_.clone(),
            file_path: definition_path.to_owned(),
            line: binding.line,
            name_range: binding.name_range.clone(),
            type_context_path: prop.file_path.clone(),
            ..Default::default()
        };
        if let Some(&index) = positions.get(&binding.binding_name) {
            let current = &result[index];
            member.source_expression = current.source_expression.clone();
            member.open_runtime_shape = current.open_runtime_shape;
            result[index] = member;
            continue;
        }
        positions.insert(binding.binding_name.clone(), result.len());
        result.push(member);
    }
    result
}

pub fn overlay_script_setup_slots(
    base: &[VueComponentSlot],
    typed: &[VueComponentSlot],
) -> Vec<VueComponentSlot> {
    let mut result = base.to_vec();
    let mut positions: HashMap<String, usize> = HashMap::with_capacity(result.len());
    for (index, slot) in result.iter().enumerate() {
        positions.insert(slot.identity_key(), index);
    }
    for slot in typed {
        let key = slot.identity_key();
        if let Some(&index) = positions.get(&key) {
            let current = &mut result[index];
            current.payload_type = slot.payload_type.clone();
            current.members =
                overlay_typed_script_setup_slot_members(&current.members, &slot.members);
            current.members_complete = slot.members_complete;
            if current.file_path.is_empty() {
                current.file_path = slot.file_path.clone();
                current.line = slot.line;
            }
            if current.name_range == AdminSourceRange::default()
                && current.file_path == slot.file_path
            {
                current.name_range = slot.name_range.clone();
            }
            continue;
        }
        positions.insert(key, result.len());
        result.push(slot.clone());
    }
    result
}

pub fn overlay_typed_script_setup_slot_members(
    base: &[VueComponentSlotMember],
    typed: &[VueComponentSlotMember],
) -> Vec<VueComponentSlotMember> {
    let mut result = base.to_vec();
    let mut positions: HashMap<String, usize> = HashMap::with_capacity(result.len());
    for (index, member) in result.iter().enumerate() {
        positions.insert(member.name.clone(), index);
    }
    for member in typed {
        if member.name.is_empty() {
            continue;
        }
        let mut member = member.clone();
        if let Some(&index) = positions.get(&member.name) {
            let current = &result[index];
            if member.type_.is_empty() {
                member.type_ = current.type_.clone();
            }
            if member.file_path.is_empty() {
                member.file_path = current.file_path.clone();
                member.line = current.line;
            }
            if member.name_range == AdminSourceRange::default()
                && member.file_path == current.file_path
            {
                member.name_range = current.name_range.clone();
            }
            result[index] = member;
            continue;
        }
        positions.insert(member.name.clone(), result.len());
        result.push(member);
    }
    result
}

pub fn overlay_resolved_script_setup_prop_members(
    base: &[VueComponentMember],
    props: &[VueComponentProp],
) -> Vec<VueComponentMember> {
    let mut result = base.to_vec();
    let mut positions: HashMap<String, usize> = HashMap::with_capacity(result.len());
    for (index, member) in result.iter().enumerate() {
        positions.insert(member.name.clone(), index);
    }
    for prop in props {
        if prop.name.is_empty() {
            continue;
        }
        if let Some(&index) = positions.get(&prop.name) {
            if result[index].type_.is_empty() {
                result[index].type_ = prop.type_.clone();
            }
            continue;
        }
        positions.insert(prop.name.clone(), result.len());
        result.push(VueComponentMember {
            name: prop.name.clone(),
            kind: VueComponentMemberKind::Prop,
            type_: prop.type_.clone(),
            file_path: prop.file_path.clone(),
            line: prop.line,
            ..Default::default()
        });
    }
    result
}
