//! Lazily resolved `<script setup>` type contracts.

use crate::*;

impl AdminComponentIndexer {
    /// Materializes compiler-macro contracts from the current type index.
    /// Repeatable: the definition retains the original type expressions.
    pub(crate) fn enrich_script_setup_type_contracts(
        &self,
        definition: &mut ComponentDefinition,
        live_files: &[AdminTypeFile],
    ) -> IndexResult<()> {
        if definition.file_path.is_empty() {
            return Ok(());
        }
        let defaults = script_setup_prop_defaults(&definition.script_setup_prop_defaults);
        let resolved_props = self.resolve_script_setup_props(definition, &defaults, live_files)?;
        definition.props = overlay_script_setup_props(&definition.props, &resolved_props);
        apply_resolved_script_setup_defaults(&mut definition.props, &defaults);
        definition.members =
            overlay_resolved_script_setup_prop_members(&definition.members, &resolved_props);
        definition.members = apply_script_setup_prop_binding_members(
            &definition.members,
            &definition.props,
            &definition.script_setup_prop_bindings,
            &definition.file_path,
        );
        self.enrich_script_setup_events(definition, live_files)?;
        self.enrich_script_setup_slots(definition, live_files)
    }

    pub(crate) fn resolve_script_setup_props(
        &self,
        definition: &ComponentDefinition,
        defaults: &HashMap<String, String>,
        live_files: &[AdminTypeFile],
    ) -> IndexResult<Vec<VueComponentProp>> {
        let mut result = Vec::new();
        for type_expression in &definition.script_setup_prop_types {
            let shape =
                self.resolve_vue_type(type_expression, &definition.file_path, live_files)?;
            for member in shape.members {
                if member.name.is_empty() {
                    continue;
                }
                let file_path = if member.definition_path.is_empty() {
                    definition.file_path.clone()
                } else {
                    member.definition_path.clone()
                };
                let mut prop = VueComponentProp {
                    required: !member.optional,
                    name: member.name,
                    type_: member.type_,
                    documentation: member.documentation,
                    file_path,
                    line: member.definition_line,
                    name_range: member.definition_range,
                    ..Default::default()
                };
                if let Some(value) = defaults.get(&prop.name).filter(|value| !value.is_empty()) {
                    prop.default = value.clone();
                    prop.required = false;
                }
                result = overlay_script_setup_props(&result, &[prop]);
            }
        }
        Ok(result)
    }

    pub(crate) fn enrich_script_setup_events(
        &self,
        definition: &mut ComponentDefinition,
        live_files: &[AdminTypeFile],
    ) -> IndexResult<()> {
        let type_expressions = definition.script_setup_event_types.clone();
        for type_expression in &type_expressions {
            let shape =
                self.resolve_vue_type(type_expression, &definition.file_path, live_files)?;
            for member in shape.members {
                if member.name.is_empty() {
                    continue;
                }
                let file_path = if member.definition_path.is_empty() {
                    definition.file_path.clone()
                } else {
                    member.definition_path.clone()
                };
                let name = member.name.clone();
                append_component_event(
                    &mut definition.events,
                    VueComponentEvent {
                        name: member.name,
                        type_: member.type_,
                        documentation: member.documentation,
                        file_path,
                        line: member.definition_line,
                        name_range: member.definition_range,
                    },
                );
                append_unique(&mut definition.emits, &name);
                append_unique(&mut definition.declared_emits, &name);
            }
            let call_events =
                self.resolve_vue_events(type_expression, &definition.file_path, live_files)?;
            for event in call_events {
                let name = event.name.clone();
                append_component_event(&mut definition.events, event);
                append_unique(&mut definition.emits, &name);
            }
        }
        Ok(())
    }

    pub(crate) fn enrich_script_setup_slots(
        &self,
        definition: &mut ComponentDefinition,
        live_files: &[AdminTypeFile],
    ) -> IndexResult<()> {
        let type_expressions = definition.script_setup_slot_types.clone();
        for type_expression in &type_expressions {
            let shape =
                self.resolve_vue_type(type_expression, &definition.file_path, live_files)?;
            let mut slots = Vec::new();
            for member in &shape.members {
                if let Some(slot) =
                    self.resolve_script_setup_slot(member, &definition.file_path, live_files)?
                {
                    slots.push(slot);
                }
            }
            definition.slots = overlay_script_setup_slots(&definition.slots, &slots);
        }
        Ok(())
    }

    pub(crate) fn resolve_script_setup_slot(
        &self,
        member: &TwigVueMember,
        definition_path: &str,
        live_files: &[AdminTypeFile],
    ) -> IndexResult<Option<VueComponentSlot>> {
        if member.name.is_empty() {
            return Ok(None);
        }
        let file_path = if member.definition_path.is_empty() {
            definition_path.to_owned()
        } else {
            member.definition_path.clone()
        };
        let mut slot = VueComponentSlot {
            name: member.name.clone(),
            file_path: file_path.clone(),
            line: member.definition_line,
            name_range: member.definition_range.clone(),
            payload_type: meteor_slot_payload_type(&member.type_),
            ..Default::default()
        };
        if slot.payload_type.is_empty() {
            slot.members_complete = true;
            return Ok(Some(slot));
        }
        let payload = self.resolve_vue_type(&slot.payload_type, &file_path, live_files)?;
        slot.members_complete = payload.complete;
        for payload_member in payload.members {
            let member_path = if payload_member.definition_path.is_empty() {
                file_path.clone()
            } else {
                payload_member.definition_path
            };
            let member_line = if payload_member.definition_line == 0 {
                slot.line
            } else {
                payload_member.definition_line
            };
            append_slot_member(
                &mut slot.members,
                VueComponentSlotMember {
                    name: payload_member.name,
                    type_: payload_member.type_,
                    file_path: member_path,
                    line: member_line,
                    name_range: payload_member.definition_range,
                },
            );
        }
        Ok(Some(slot))
    }
}
