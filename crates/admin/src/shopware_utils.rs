//! Shopware.Utils resolution on AdminComponentIndexer.

use crate::*;

fn named_member(members: &[TwigVueMember], name: &str) -> Option<TwigVueMember> {
    twig_vue_member_named(members, name)
}

impl AdminComponentIndexer {
    /// Resolves one receiver against the indexed default export of
    /// `core/service/util.service`.
    pub fn resolve_shopware_utils(
        &self,
        receiver: &str,
        context_path: &str,
    ) -> IndexResult<VueTypeShape> {
        let Some(segments) = static_expression_path(receiver) else {
            return Ok(VueTypeShape::default());
        };
        let names = static_expression_segment_names(&segments);
        if names.len() != segments.len() {
            return Ok(VueTypeShape::default());
        }
        let live_files = self.live_type_file_overlays(&[]);
        let Some((declaration, declaration_context)) =
            self.resolve_admin_type_declaration(context_path, SHOPWARE_UTILS_TYPE, &live_files)?
        else {
            return Ok(VueTypeShape {
                type_: SHOPWARE_UTILS_TYPE.to_owned(),
                ..Default::default()
            });
        };
        let (mut shape, mut current_context, _) = self.resolve_shopware_utility_declaration(
            &declaration,
            &declaration_context,
            &mut HashSet::new(),
            &live_files,
        )?;
        for name in &names {
            shape =
                self.materialize_shopware_utility_shape(shape, &current_context, &live_files)?;
            let Some(member) = named_member(&shape.members, name) else {
                return Ok(VueTypeShape::default());
            };
            if !member.nested_members.is_empty() || member.nested_complete {
                shape = VueTypeShape {
                    type_: member.type_,
                    members: member.nested_members,
                    complete: member.nested_complete,
                };
                continue;
            }
            let (next, next_context, resolved) = self.resolve_shopware_utility_value(
                &member.type_,
                &current_context,
                &mut HashSet::new(),
                &live_files,
            )?;
            if !resolved {
                return Ok(VueTypeShape::default());
            }
            shape = next;
            current_context = next_context;
        }
        self.materialize_shopware_utility_shape(shape, &current_context, &live_files)
    }

    /// The explicitly declared `Events` map behind
    /// `Shopware.Utils.EventBus`.
    pub fn resolve_shopware_event_bus_events(
        &self,
        context_path: &str,
    ) -> IndexResult<VueTypeShape> {
        let live_files = self.live_type_file_overlays(&[]);
        let Some((declaration, declaration_context)) =
            self.resolve_admin_type_declaration(context_path, SHOPWARE_UTILS_TYPE, &live_files)?
        else {
            return Ok(VueTypeShape::default());
        };
        let (root_shape, root_context, resolved) = self.resolve_shopware_utility_declaration(
            &declaration,
            &declaration_context,
            &mut HashSet::new(),
            &live_files,
        )?;
        if !resolved {
            return Ok(VueTypeShape::default());
        }
        let Some(event_bus) = named_member(&root_shape.members, "EventBus") else {
            return Ok(VueTypeShape::default());
        };
        if event_bus.type_.is_empty() {
            return Ok(VueTypeShape::default());
        }
        let (event_bus_shape, event_bus_context, resolved) = self.resolve_shopware_utility_value(
            &event_bus.type_,
            &root_context,
            &mut HashSet::new(),
            &live_files,
        )?;
        if !resolved {
            return Ok(VueTypeShape::default());
        }
        let (type_name, arguments) = parse_admin_named_type(&event_bus_shape.type_);
        if type_name != "Emitter" || arguments.len() != 1 {
            return Ok(VueTypeShape::default());
        }
        self.resolve_vue_type_impl(
            &arguments[0],
            &event_bus_context,
            &mut HashSet::new(),
            &HashMap::new(),
            &live_files,
        )
    }

    pub fn resolve_shopware_event_bus_event(
        &self,
        name: &str,
        context_path: &str,
    ) -> IndexResult<Option<TwigVueMember>> {
        let shape = self.resolve_shopware_event_bus_events(context_path)?;
        Ok(named_member(&shape.members, name))
    }

    /// Recognizes the typed key that owns a Shopware EventBus event; a
    /// same-named property in an unrelated interface is rejected by its
    /// resolved declaration source and range.
    pub(crate) fn shopware_event_bus_event_at_definition_range(
        &self,
        file_path: &str,
        range: TextRange,
        line_index: &LineIndex,
    ) -> IndexResult<Option<TwigVueMember>> {
        if file_path.is_empty() || range.end() <= range.start() {
            return Ok(None);
        }
        let live_files = self.live_type_file_overlays(&[]);
        let Some(type_file) = self.admin_type_file_for_resolution(file_path, &live_files)? else {
            return Ok(None);
        };
        for declaration in &type_file.declarations {
            for candidate in &declaration.members {
                if !admin_source_range_overlaps_text_range(
                    &candidate.definition_range,
                    range,
                    line_index,
                ) {
                    continue;
                }
                let Some(event) =
                    self.resolve_shopware_event_bus_event(&candidate.name, file_path)?
                else {
                    continue;
                };
                if normalize_definition_path(&event.definition_path)
                    != normalize_definition_path(file_path)
                    || event.definition_range != candidate.definition_range
                {
                    continue;
                }
                return Ok(Some(event));
            }
        }
        Ok(None)
    }

    pub(crate) fn materialize_shopware_utility_shape(
        &self,
        shape: VueTypeShape,
        context_path: &str,
        live_files: &HashMap<String, AdminTypeFile>,
    ) -> IndexResult<VueTypeShape> {
        let mut result = shape;
        for member in &mut result.members {
            if member.type_.is_empty()
                || !member.nested_members.is_empty()
                || member.nested_complete
            {
                continue;
            }
            let (resolved, _, found) = self.resolve_shopware_utility_value(
                &member.type_,
                context_path,
                &mut HashSet::new(),
                live_files,
            )?;
            if found && !resolved.type_.is_empty() {
                member.type_ = resolved.type_;
            }
        }
        Ok(result)
    }

    /// `(shape, context_path, found)` of a `Shopware.Utils` value.
    pub(crate) fn resolve_shopware_utility_value(
        &self,
        value: &str,
        context_path: &str,
        seen: &mut HashSet<String>,
        live_files: &HashMap<String, AdminTypeFile>,
    ) -> IndexResult<(VueTypeShape, String, bool)> {
        let value = value.trim();
        let shape_of = |type_: &str| VueTypeShape {
            type_: type_.to_owned(),
            ..Default::default()
        };
        if value.is_empty() {
            return Ok((VueTypeShape::default(), context_path.to_owned(), false));
        }
        if vue_callable_signature(value).is_some() {
            return Ok((shape_of(value), context_path.to_owned(), true));
        }
        let (named_type, type_arguments) = parse_admin_named_type(value);
        if !named_type.is_empty()
            && !type_arguments.is_empty()
            && let Some(builtin) =
                admin_javascript_builtin_shape(value, &named_type, &type_arguments)
        {
            return Ok((builtin, context_path.to_owned(), true));
        }
        let parts: Vec<&str> = value.split('.').collect();
        if !is_admin_type_identifier(parts[0]) {
            return Ok((shape_of(value), context_path.to_owned(), true));
        }
        let key = format!("{}\x00utility\x00{}", filepath::clean(context_path), value);
        if seen.contains(&key) {
            return Ok((shape_of(value), context_path.to_owned(), false));
        }
        seen.insert(key.clone());
        let result = self.resolve_shopware_utility_value_unseen(
            value,
            context_path,
            &parts,
            &named_type,
            &type_arguments,
            seen,
            live_files,
        );
        seen.remove(&key);
        result
    }

    fn resolve_shopware_utility_value_unseen(
        &self,
        value: &str,
        context_path: &str,
        parts: &[&str],
        named_type: &str,
        type_arguments: &[String],
        seen: &mut HashSet<String>,
        live_files: &HashMap<String, AdminTypeFile>,
    ) -> IndexResult<(VueTypeShape, String, bool)> {
        let Some((declaration, declaration_context)) =
            self.resolve_admin_type_declaration(context_path, parts[0], live_files)?
        else {
            if !named_type.is_empty()
                && let Some(builtin) =
                    admin_javascript_builtin_shape(value, named_type, type_arguments)
            {
                return Ok((builtin, context_path.to_owned(), true));
            }
            if self.shopware_utility_imported_value(context_path, parts[0], live_files) {
                return Ok((
                    VueTypeShape {
                        type_: "Function".to_owned(),
                        ..Default::default()
                    },
                    context_path.to_owned(),
                    true,
                ));
            }
            return Ok((
                VueTypeShape {
                    type_: value.to_owned(),
                    ..Default::default()
                },
                context_path.to_owned(),
                false,
            ));
        };
        let (mut shape, mut resolved_context, resolved) = self
            .resolve_shopware_utility_declaration(
                &declaration,
                &declaration_context,
                seen,
                live_files,
            )?;
        if !resolved {
            return Ok((shape, resolved_context, resolved));
        }
        for part in &parts[1..] {
            shape =
                self.materialize_shopware_utility_shape(shape, &resolved_context, live_files)?;
            let Some(member) = named_member(&shape.members, part) else {
                return Ok((VueTypeShape::default(), resolved_context, false));
            };
            if !member.nested_members.is_empty() || member.nested_complete {
                shape = VueTypeShape {
                    type_: member.type_,
                    members: member.nested_members,
                    complete: member.nested_complete,
                };
                continue;
            }
            let (next, next_context, resolved) = self.resolve_shopware_utility_value(
                &member.type_,
                &resolved_context,
                seen,
                live_files,
            )?;
            if !resolved {
                return Ok((next, next_context, resolved));
            }
            shape = next;
            resolved_context = next_context;
        }
        Ok((shape, resolved_context, true))
    }

    pub(crate) fn resolve_shopware_utility_declaration(
        &self,
        declaration: &AdminTypeDeclaration,
        context_path: &str,
        seen: &mut HashSet<String>,
        live_files: &HashMap<String, AdminTypeFile>,
    ) -> IndexResult<(VueTypeShape, String, bool)> {
        if !declaration.alias.is_empty() {
            return self.resolve_shopware_utility_value(
                &declaration.alias,
                context_path,
                seen,
                live_files,
            );
        }
        Ok((
            VueTypeShape {
                type_: declaration.name.clone(),
                members: declaration.members.clone(),
                complete: declaration.interface && !declaration.open,
            },
            context_path.to_owned(),
            true,
        ))
    }

    pub(crate) fn shopware_utility_imported_value(
        &self,
        context_path: &str,
        name: &str,
        live_files: &HashMap<String, AdminTypeFile>,
    ) -> bool {
        match self.admin_type_file_for_resolution(context_path, live_files) {
            Ok(Some(type_file)) => type_file
                .imports
                .iter()
                .any(|import| import.local_name == name),
            _ => false,
        }
    }

    pub(crate) fn resolve_shopware_utils_expression_type(
        &self,
        expression: &str,
        context_path: &str,
    ) -> IndexResult<Option<ResolvedVueExpressionType>> {
        let Some((segments, incomplete)) =
            javascript_static_expression(expression, "Shopware.Utils")
        else {
            return Ok(None);
        };
        let Some((last, receiver_segments)) = segments.split_last() else {
            return Ok(None);
        };
        if incomplete {
            return Ok(None);
        }
        if receiver_segments
            .iter()
            .any(|segment| segment.called || segment.indexed || segment.name.is_empty())
        {
            return Ok(None);
        }
        if last.indexed || last.name.is_empty() {
            return Ok(None);
        }
        let receiver: Vec<&str> = receiver_segments
            .iter()
            .map(|segment| segment.name.as_str())
            .collect();
        let shape = self.resolve_shopware_utils(&receiver.join("."), context_path)?;
        let Some(member) = named_member(&shape.members, &last.name) else {
            return Ok(None);
        };
        if member.type_.is_empty() {
            return Ok(None);
        }
        let mut member_type = member.type_;
        if last.called {
            member_type = vue_callable_return_type(&member_type);
            if member_type.is_empty() {
                return Ok(None);
            }
        }
        Ok(Some(ResolvedVueExpressionType {
            type_: member_type,
            context_path: member.definition_path,
            open_runtime_shape: false,
        }))
    }
}

/// Whether a persisted UTF-16 range overlaps a byte range of the document.
pub(crate) fn admin_source_range_overlaps_text_range(
    source_range: &AdminSourceRange,
    text_range: TextRange,
    line_index: &LineIndex,
) -> bool {
    if text_range.end() <= text_range.start() {
        return false;
    }
    let start = line_index.offset_utf16(source_range.start_line, source_range.start_character);
    let end = line_index.offset_utf16(source_range.end_line, source_range.end_character);
    start < u32::from(text_range.end()) && end > u32::from(text_range.start())
}
