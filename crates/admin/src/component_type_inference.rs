//! Late type inference for effective components.

use crate::*;

/// A resolved expression type and whether it was found. The value is kept
/// even when not found because `??` merges partial chain results.
pub(crate) type ResolvedExpression = IndexResult<(ResolvedVueExpressionType, bool)>;

fn resolved(type_: String, context_path: &str) -> ResolvedVueExpressionType {
    ResolvedVueExpressionType {
        type_,
        context_path: context_path.to_owned(),
        open_runtime_shape: false,
    }
}

/// `unknown ?? default`: an unresolved left side holds where its member
/// chain stopped, not its value, so only the default is known. The value
/// may be anything else too, which makes the shape open: its members are
/// offered but none is reported as unknown.
pub(crate) fn unknown_or_default(
    mut default: ResolvedVueExpressionType,
    found: bool,
) -> (ResolvedVueExpressionType, bool) {
    default.open_runtime_shape = true;
    let found = found && !default.type_.is_empty();
    (default, found)
}

fn not_found() -> ResolvedExpression {
    Ok((ResolvedVueExpressionType::default(), false))
}

impl AdminComponentIndexer {
    /// Resolves legacy JavaScript return expressions after inheritance and
    /// mixins have been composed.
    pub(crate) fn enrich_effective_component_member_types(
        &self,
        component: &mut VueComponent,
    ) -> IndexResult<()> {
        if component.members.is_empty() {
            return Ok(());
        }
        for member in &mut component.members {
            if member.kind != VueComponentMemberKind::Inject || !member.type_.is_empty() {
                continue;
            }
            if let Some(service) = self.service_type(&member.name)? {
                member.type_ = service.type_;
                member.type_context_path = service.context_path;
                member.open_runtime_shape = true;
            }
        }
        for _pass in 0..component.members.len() {
            let mut changed = false;
            for member_index in 0..component.members.len() {
                let member = &component.members[member_index];
                if !component_member_needs_inferred_type(member) {
                    continue;
                }
                let context = component_member_type_context(member, component);
                let (resolved, found) = if !member.source_expression.is_empty() {
                    let expression = member.source_expression.clone();
                    self.resolve_component_expression_type(component, &expression, &context)?
                } else if member.kind == VueComponentMemberKind::Method
                    || member.type_.trim().is_empty()
                {
                    let returns = member.return_expressions.clone();
                    self.resolve_guarded_returns_type(component, &returns, &context)?
                } else {
                    continue;
                };
                if !found || resolved.type_.is_empty() {
                    continue;
                }
                let member = &mut component.members[member_index];
                let mut inferred_type = resolved.type_.clone();
                // `mapActions` takes the function itself, a method returns.
                let mapped = member.type_.is_empty() && resolved.type_.contains("=>");
                if member.kind == VueComponentMemberKind::Method && !mapped {
                    inferred_type = vue_callable_with_return_type(&member.type_, &resolved.type_);
                }
                let context_changed = !resolved.context_path.is_empty()
                    && member.type_context_path != resolved.context_path;
                if member.type_ == inferred_type && !context_changed {
                    continue;
                }
                member.type_ = inferred_type;
                member.open_runtime_shape =
                    member.open_runtime_shape || resolved.open_runtime_shape;
                if !resolved.context_path.is_empty() {
                    member.type_context_path = resolved.context_path;
                }
                changed = true;
            }
            let flow_changed = self.enrich_effective_component_assignment_types(component)?;
            if !(changed || flow_changed) {
                break;
            }
        }
        Ok(())
    }

    /// The type behind the guards of a function
    /// (`if (this.product) { return …; } return null;`). Empty returns are
    /// left out, as the `null` a data property starts with is.
    fn resolve_guarded_returns_type(
        &self,
        component: &VueComponent,
        returns: &[String],
        context_path: &str,
    ) -> ResolvedExpression {
        let mut result = ResolvedVueExpressionType::default();
        for expression in returns {
            if matches!(expression.as_str(), "null" | "undefined") {
                continue;
            }
            let (resolved, found) =
                self.resolve_component_expression_type(component, expression, context_path)?;
            if !found || resolved.type_.is_empty() {
                // One unresolved branch leaves the whole type open.
                return not_found();
            }
            result.type_ = merge_vue_types(&[&result.type_, &resolved.type_]);
            result.open_runtime_shape |= resolved.open_runtime_shape;
            if result.context_path.is_empty() {
                result.context_path = resolved.context_path;
            }
        }
        let found = !result.type_.is_empty();
        Ok((result, found))
    }

    pub(crate) fn enrich_effective_component_assignment_types(
        &self,
        component: &mut VueComponent,
    ) -> IndexResult<bool> {
        if component.assignments.is_empty() {
            return Ok(false);
        }
        let mut assignments: HashMap<String, Vec<VueComponentAssignment>> = HashMap::new();
        for assignment in &component.assignments {
            if !assignment.target.is_empty() && !assignment.expression.is_empty() {
                assignments
                    .entry(assignment.target.clone())
                    .or_default()
                    .push(assignment.clone());
            }
        }
        let mut changed = false;
        for member_index in 0..component.members.len() {
            let member = component.members[member_index].clone();
            let Some(writes) = assignments.get(&member.name) else {
                continue;
            };
            if member.kind != VueComponentMemberKind::Data || writes.is_empty() {
                continue;
            }

            let mut initial_type = String::new();
            if !member.source_expression.is_empty() {
                let context = component_member_type_context(&member, component);
                let (resolved, found) = self.resolve_component_expression_type(
                    component,
                    &member.source_expression,
                    &context,
                )?;
                if found {
                    initial_type = resolved.type_;
                }
            }
            if initial_type.is_empty() && is_weak_vue_flow_seed(&member.type_) {
                initial_type = member.type_.clone();
            }
            if !member.type_.is_empty()
                && !is_weak_vue_flow_seed(&initial_type)
                && !is_weak_vue_flow_seed(&member.type_)
            {
                continue;
            }

            let mut assignment_types = Vec::with_capacity(writes.len());
            let mut context_path = String::new();
            let mut open_runtime_shape = false;
            for assignment in writes {
                let assignment_context = if assignment.file_path.is_empty() {
                    component_member_type_context(&member, component)
                } else {
                    assignment.file_path.clone()
                };
                let (resolved, found) = self.resolve_component_expression_type(
                    component,
                    &assignment.expression,
                    &assignment_context,
                )?;
                if !found || resolved.type_.is_empty() {
                    continue;
                }
                assignment_types.push(resolved.type_);
                open_runtime_shape = open_runtime_shape
                    || vue_runtime_object_literal_expression(&assignment.expression);
                if context_path.is_empty() {
                    context_path = resolved.context_path;
                }
            }
            let flow_type = merge_vue_assignment_types(&initial_type, &assignment_types);
            let member = &mut component.members[member_index];
            if open_runtime_shape && !member.open_runtime_shape {
                member.open_runtime_shape = true;
                changed = true;
            }
            if flow_type.is_empty() || flow_type == member.type_ {
                continue;
            }
            member.type_ = flow_type;
            if !context_path.is_empty() {
                member.type_context_path = context_path;
            }
            changed = true;
        }
        Ok(changed)
    }
}

pub(crate) fn merge_vue_assignment_types(initial_type: &str, assignments: &[String]) -> String {
    let mut alternatives: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    let mut informative = false;
    let mut append_type = |value: &str| {
        for entry in split_admin_type_top_level(value, b'|') {
            let entry = entry.trim();
            if entry.is_empty() || !seen.insert(entry.to_owned()) {
                continue;
            }
            alternatives.push(entry.to_owned());
            if !is_weak_type_entry(entry) {
                informative = true;
            }
        }
    };
    for assignment in assignments {
        append_type(assignment);
    }
    append_type(initial_type);
    if !informative {
        return String::new();
    }
    alternatives
        .into_iter()
        .filter(|alternative| {
            !matches!(
                alternative.as_str(),
                "any"
                    | "unknown"
                    | "Array"
                    | "Object"
                    | "Array<any>"
                    | "Array<unknown>"
                    | "ReadonlyArray<any>"
                    | "ReadonlyArray<unknown>"
            )
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

pub(crate) fn component_member_needs_inferred_type(member: &VueComponentMember) -> bool {
    if member.kind != VueComponentMemberKind::Method {
        return member.type_.trim().is_empty()
            || !member.source_expression.is_empty() && is_weak_vue_flow_seed(&member.type_);
    }
    // A literal is only `Object` or `Array` until its fields are known.
    member.type_.trim().is_empty()
        || matches!(
            vue_callable_return_type(&member.type_).trim(),
            "unknown" | "Object" | "Array"
        )
}

pub(crate) fn component_member_type_context(
    member: &VueComponentMember,
    component: &VueComponent,
) -> String {
    [
        &member.type_context_path,
        &member.file_path,
        &component.definition_path,
        &component.file_path,
    ]
    .into_iter()
    .find(|candidate| !candidate.is_empty())
    .cloned()
    .unwrap_or_default()
}

pub(crate) fn vue_callable_with_return_type(signature: &str, return_type: &str) -> String {
    let signature = signature.trim();
    if signature.is_empty() {
        return format!("() => {return_type}");
    }
    if !signature.starts_with('(') {
        return signature.to_owned();
    }
    match matching_slot_delimiter(signature, 0, b'(', b')') {
        Some(close) => format!("{} => {}", signature[..close + 1].trim(), return_type),
        None => signature.to_owned(),
    }
}

fn with_awaited(
    mut value: (ResolvedVueExpressionType, bool),
    awaited: bool,
) -> (ResolvedVueExpressionType, bool) {
    if value.1 && awaited {
        value.0.type_ = vue_awaited_type(&value.0.type_);
    }
    value
}

/// The two values of `condition ? value : value`.
pub(crate) fn conditional_values(expression: &str) -> Option<(String, String)> {
    if !expression.contains('?') || index_vue_top_level_operator(expression, "=>").is_some() {
        return None;
    }
    split_vue_conditional_expression(expression)
}

/// `(expression)` and the members read from it.
fn parenthesized_member_chain(expression: &str) -> Option<(&str, Vec<VueStaticExpressionSegment>)> {
    if !expression.starts_with('(') {
        return None;
    }
    let close = matching_slot_delimiter(expression, 0, b'(', b')')?;
    let (segments, end) = vue_static_expression_segments(expression, close + 1)?;
    (!segments.is_empty() && expression[end..].trim().is_empty())
        .then(|| (expression[1..close].trim(), segments))
}

/// The class of `new Map<string, Item>()` and what follows it. A new entity
/// collection has the entity its constructor names.
pub(crate) fn created_member_chain(
    expression: &str,
) -> Option<(String, Vec<VueStaticExpressionSegment>)> {
    let created = expression.strip_prefix("new ")?;
    let open = created.find('(')?;
    let close = matching_slot_delimiter(created, open, b'(', b')')?;
    let (segments, end) = vue_static_expression_segments(created, close + 1)?;
    let class = created[..open].trim();
    if class.is_empty() || !created[end..].trim().is_empty() {
        return None;
    }
    let mut type_ = class.to_owned();
    if class.rsplit('.').next() == Some("EntityCollection") {
        let arguments = split_slot_top_level(&created[open + 1..close], b',');
        let entity = arguments
            .get(1)
            .and_then(|name| entity_name_literal(name))?;
        type_ = format!("EntityCollection<'{entity}'>");
    }
    Some((type_, segments))
}

/// `….create('product')` and what follows it.
fn repository_member_chain(expression: &str) -> Option<(&str, Vec<VueStaticExpressionSegment>)> {
    let open = expression.find(".create(")? + ".create".len();
    let close = matching_slot_delimiter(expression, open, b'(', b')')?;
    let repository = &expression[..=close];
    vue_repository_entity_argument(repository)?;
    let (segments, end) = vue_static_expression_segments(expression, close + 1)?;
    (!segments.is_empty() && expression[end..].trim().is_empty()).then_some((repository, segments))
}

impl AdminComponentIndexer {
    pub(crate) fn resolve_component_expression_type(
        &self,
        component: &VueComponent,
        expression: &str,
        context_path: &str,
    ) -> ResolvedExpression {
        let mut expression = trim_vue_source_expression(expression);
        if expression.is_empty() {
            return not_found();
        }
        if let Some((when_true, when_false)) = conditional_values(&expression) {
            return self.resolve_guarded_returns_type(
                component,
                &[when_true, when_false],
                context_path,
            );
        }
        if let Some((left, right)) = split_vue_top_level_operator(&expression, "??") {
            let (left_resolved, left_found) =
                self.resolve_component_expression_type(component, &left, context_path)?;
            let (right_resolved, right_found) =
                self.resolve_component_expression_type(component, &right, context_path)?;
            if !left_found {
                return Ok(unknown_or_default(right_resolved, right_found));
            }
            let mut result = left_resolved.clone();
            result.type_ = merge_vue_nullish_types(&left_resolved.type_, &right_resolved.type_);
            if result.context_path.is_empty() {
                result.context_path = right_resolved.context_path;
            }
            let found = !result.type_.is_empty();
            return Ok((result, found));
        }
        let asserted = vue_type_assertion(&expression);
        if !asserted.is_empty() {
            return Ok((resolved(asserted, context_path), true));
        }
        let mut awaited = false;
        while let Some(rest) = expression.strip_prefix("await ") {
            awaited = true;
            expression = rest.trim().to_owned();
        }
        let transform = self.resolve_vue_object_transform_expression_type(
            &expression,
            context_path,
            Some(&|argument: &str| {
                self.resolve_component_expression_type(component, argument, context_path)
            }),
        )?;
        if transform.1 {
            return Ok(with_awaited(transform, awaited));
        }
        if let Some(argument) = vue_repository_entity_argument(&expression)
            && let Some(entity) = self.repository_entity_name(component, argument, context_path)?
        {
            return Ok((
                resolved(format!("Repository<'{entity}'>"), context_path),
                true,
            ));
        }
        if let Some((inner, segments)) = parenthesized_member_chain(&expression) {
            // `(await this.load()).items`, `(this.items ?? []).filter(…)`
            let (inner, found) =
                self.resolve_component_expression_type(component, inner, context_path)?;
            if !found {
                return not_found();
            }
            let result = self.resolve_vue_static_type_chain(
                &inner.type_,
                &inner.context_path,
                &segments,
                &[],
            )?;
            return Ok(with_awaited(result, awaited));
        }
        if let Some((created, segments)) = created_member_chain(&expression) {
            // An unknown class says less than what is assigned later.
            if self
                .resolve_vue_type(&created, context_path, &[])?
                .members
                .is_empty()
            {
                return not_found();
            }
            let result =
                self.resolve_vue_static_type_chain(&created, context_path, &segments, &[])?;
            return Ok(with_awaited(result, awaited));
        }
        if let Some((repository, segments)) = repository_member_chain(&expression) {
            let (repository, found) =
                self.resolve_component_expression_type(component, repository, context_path)?;
            if !found {
                return not_found();
            }
            let result = self.resolve_vue_static_type_chain(
                &repository.type_,
                context_path,
                &segments,
                &[],
            )?;
            return Ok(with_awaited(result, awaited));
        }
        if let Some(found) =
            self.resolve_shopware_context_expression_type(&expression, context_path)?
        {
            return Ok(with_awaited((found, true), awaited));
        }
        if let Some(found) =
            self.resolve_shopware_utils_expression_type(&expression, context_path)?
        {
            return Ok(with_awaited((found, true), awaited));
        }
        if let Some(named) = self.with_store_name_constant(&expression)? {
            expression = named;
        }
        if let Some((store_name, segments)) = vue_static_store_expression(&expression) {
            let (mut result, found) = self.resolve_vue_static_type_chain(
                &format!("AdminStore<'{store_name}'>"),
                context_path,
                &segments,
                &[],
            )?;
            if !found {
                return Ok((result, found));
            }
            if awaited {
                result.type_ = vue_awaited_type(&result.type_);
            }
            result.open_runtime_shape =
                self.store_expression_has_open_runtime_shape(&store_name, &segments);
            let found = !result.type_.is_empty();
            return Ok((result, found));
        }
        if let Some((service, segments)) = vue_static_service_expression(&expression) {
            let Some(service) = self.service_type(&service)? else {
                return not_found();
            };
            let result = self.resolve_vue_static_type_chain(
                &service.type_,
                &service.context_path,
                &segments,
                &[],
            )?;
            return Ok(with_awaited(result, awaited));
        }
        if let Some(segments) = vue_static_this_expression(&expression)
            && !segments.is_empty()
        {
            let root = component
                .template_member(&segments[0].name)
                .or_else(|| vue_builtin_member(&segments[0].name));
            let Some(root) = root else {
                return not_found();
            };
            if root.type_.is_empty() {
                return not_found();
            }
            let root_context = component_member_type_context(&root, component);
            let Some(root_type) = twig_vue_receiver_type(&root.type_, segments[0].called) else {
                return not_found();
            };
            let (mut result, found) = self.resolve_vue_static_type_chain_with_optional(
                &root_type,
                &root_context,
                &segments[1..],
                segments[0].optional,
                &[],
            )?;
            if !found {
                return Ok((result, found));
            }
            if awaited {
                result.type_ = vue_awaited_type(&result.type_);
            }
            result.open_runtime_shape = root.open_runtime_shape;
            let found = !result.type_.is_empty();
            return Ok((result, found));
        }
        if let Some(literal) = javascript_literal(&expression) {
            let mut result = resolved(String::new(), context_path);
            let mut unresolved = false;
            result.type_ = literal_type(&literal, &mut |value| {
                let (value, found) =
                    self.resolve_component_expression_type(component, value, context_path)?;
                unresolved |= !found;
                Ok(if found { value.type_ } else { String::new() })
            })?;
            // A list with unknown items can hold other fields as well.
            result.open_runtime_shape = expression.starts_with('{') || unresolved;
            return Ok((result, true));
        }
        let inferred = vue_static_literal_type(&expression);
        if !inferred.is_empty() {
            return Ok((resolved(inferred, context_path), true));
        }
        let inferred = vue_expression_text_type(&expression, None);
        if !inferred.is_empty() {
            return Ok((resolved(inferred, context_path), true));
        }
        not_found()
    }

    /// The entity name `argument` evaluates to: a literal, the `entity` of an
    /// association (`this.product.media.entity`), or a fallback between them.
    fn repository_entity_name(
        &self,
        component: &VueComponent,
        argument: &str,
        context_path: &str,
    ) -> IndexResult<Option<String>> {
        if let Some(name) = entity_name_literal(argument) {
            return Ok(Some(name));
        }
        for operator in ["??", "||"] {
            let Some((left, right)) = split_vue_top_level_operator(argument, operator) else {
                continue;
            };
            // A literal fallback states the name, whatever the left side is.
            if let Some(name) = entity_name_literal(&right) {
                return Ok(Some(name));
            }
            let left = self.repository_entity_name(component, &left, context_path)?;
            let right = self.repository_entity_name(component, &right, context_path)?;
            return Ok(left.filter(|name| right.as_ref() == Some(name)));
        }
        let (resolved, found) =
            self.resolve_component_expression_type(component, argument, context_path)?;
        if !found {
            return Ok(None);
        }
        Ok(entity_name_literal(&without_vue_nullish_type(
            &resolved.type_,
        )))
    }

    /// Conservatively resolves a standalone Administration JavaScript or
    /// TypeScript expression without component-instance scope.
    pub fn resolve_javascript_expression_type(
        &self,
        expression: &str,
        context_path: &str,
    ) -> IndexResult<Option<String>> {
        let (resolved, found) = self.resolve_component_expression_type(
            &VueComponent::default(),
            expression,
            context_path,
        )?;
        Ok((found && !resolved.type_.is_empty()).then_some(resolved.type_))
    }

    pub(crate) fn store_expression_has_open_runtime_shape(
        &self,
        store_name: &str,
        segments: &[VueStaticExpressionSegment],
    ) -> bool {
        if store_name.is_empty() || segments.is_empty() || segments[0].called || segments[0].indexed
        {
            return false;
        }
        let Ok(stores) = self.get_store(store_name) else {
            return false;
        };
        stores.iter().any(|store| {
            store
                .member(&segments[0].name)
                .is_some_and(|member| member.open_runtime_shape)
        })
    }

    pub(crate) fn resolve_vue_static_type_chain(
        &self,
        root_type: &str,
        context_path: &str,
        segments: &[VueStaticExpressionSegment],
        live_files: &[AdminTypeFile],
    ) -> ResolvedExpression {
        self.resolve_vue_static_type_chain_with_optional(
            root_type,
            context_path,
            segments,
            false,
            live_files,
        )
    }

    pub(crate) fn resolve_vue_static_type_chain_with_optional(
        &self,
        root_type: &str,
        context_path: &str,
        segments: &[VueStaticExpressionSegment],
        mut optional: bool,
        live_files: &[AdminTypeFile],
    ) -> ResolvedExpression {
        let mut current = resolved(root_type.to_owned(), context_path);
        self.follow_api_responses(&mut current)?;
        for segment in segments {
            let mut receiver_type = current.type_.clone();
            if optional || segment.optional {
                receiver_type = without_vue_nullish_type(&receiver_type);
            }
            if segment.indexed {
                let Some((indexed_type, indexed_context)) = self.resolve_vue_indexed_access_type(
                    &receiver_type,
                    &segment.index_expression,
                    &current.context_path,
                    live_files,
                )?
                else {
                    return Ok((current, false));
                };
                current.type_ = indexed_type;
                if !indexed_context.is_empty() {
                    current.context_path = indexed_context;
                }
                optional = optional || segment.optional;
                continue;
            }
            let shape = self.resolve_vue_type(&receiver_type, &current.context_path, live_files)?;
            let member = match twig_vue_member_named(&shape.members, &segment.name) {
                Some(member) if !member.type_.is_empty() => member.clone(),
                _ => return Ok((current, false)),
            };
            current.type_ = member.type_.clone();
            if !member.definition_path.is_empty() {
                current.context_path = member.definition_path.clone();
            }
            if segment.called {
                let Some(called_type) = self.resolve_vue_static_call_type(
                    &receiver_type,
                    &member,
                    segment,
                    &current.context_path,
                )?
                else {
                    return Ok((current, false));
                };
                current.type_ = called_type;
            }
            self.follow_api_responses(&mut current)?;
            optional = optional || segment.optional;
        }
        if optional && !current.type_.is_empty() {
            current.type_ = merge_vue_types(&[&current.type_, "undefined"]);
        }
        let found = !current.type_.is_empty();
        Ok((current, found))
    }

    /// `(type, context_path)` of an indexed access; `None` when not found.
    pub(crate) fn resolve_vue_indexed_access_type(
        &self,
        receiver_type: &str,
        index_expression: &str,
        context_path: &str,
        live_files: &[AdminTypeFile],
    ) -> IndexResult<Option<(String, String)>> {
        self.resolve_vue_indexed_access_type_with_index_type(
            receiver_type,
            index_expression,
            &vue_static_index_expression_type(index_expression),
            context_path,
            live_files,
        )
    }

    pub(crate) fn resolve_vue_indexed_access_type_with_index_type(
        &self,
        receiver_type: &str,
        index_expression: &str,
        index_type: &str,
        context_path: &str,
        live_files: &[AdminTypeFile],
    ) -> IndexResult<Option<(String, String)>> {
        let receiver_type = receiver_type.trim();
        let index_expression = index_expression.trim();
        let index_type = index_type.trim();
        if receiver_type.is_empty() || index_expression.is_empty() {
            return Ok(None);
        }
        let union = split_admin_type_top_level(receiver_type, b'|');
        if union.len() > 1 {
            let mut result_type = String::new();
            let mut result_context = String::new();
            for branch in &union {
                let branch = branch.trim();
                if matches!(branch, "null" | "undefined" | "never") {
                    continue;
                }
                let Some((branch_type, branch_context)) = self
                    .resolve_vue_indexed_access_type_with_index_type(
                        branch,
                        index_expression,
                        index_type,
                        context_path,
                        live_files,
                    )?
                else {
                    return Ok(None);
                };
                result_type = merge_vue_types(&[&result_type, &branch_type]);
                if result_context.is_empty() {
                    result_context = branch_context;
                } else if branch_context != result_context {
                    result_context = context_path.to_owned();
                }
            }
            return Ok((!result_type.is_empty()).then_some((result_type, result_context)));
        }

        let value = normalize_vue_iterable_type(receiver_type);
        let (name, arguments) = parse_admin_named_type(&value);
        if arguments.len() == 2 {
            let short_name = name
                .rsplit_once('.')
                .map_or(name.as_str(), |(_, short)| short);
            if short_name == "Record" {
                return Ok(Some((
                    arguments[1].trim().to_owned(),
                    context_path.to_owned(),
                )));
            }
        }
        if value.len() >= 2
            && value.as_bytes()[0] == b'['
            && matching_slot_delimiter(&value, 0, b'[', b']') == Some(value.len() - 1)
        {
            let Ok(position) = index_expression.parse::<i64>() else {
                return Ok(None);
            };
            if position < 0 {
                return Ok(None);
            }
            let items = split_slot_top_level(&value[1..value.len() - 1], b',');
            let Some(item) = items.get(position as usize) else {
                return Ok(None);
            };
            return Ok(Some((item.trim().to_owned(), context_path.to_owned())));
        }
        if index_expression.parse::<i64>().is_ok()
            || without_vue_nullish_type(index_type) == "number"
        {
            if value == "string" {
                return Ok(Some(("string".to_owned(), context_path.to_owned())));
            }
            let element_type = vue_iterable_element_type(&value);
            if !element_type.is_empty() {
                return Ok(Some((element_type, context_path.to_owned())));
            }
        }
        let key = admin_type_string_literal(index_expression);
        if key.is_empty() {
            return Ok(None);
        }
        let shape = self.resolve_vue_type(&value, context_path, live_files)?;
        let Some(member) = twig_vue_member_named(&shape.members, &key) else {
            return Ok(None);
        };
        if member.type_.is_empty() {
            return Ok(None);
        }
        let context = if member.definition_path.is_empty() {
            context_path.to_owned()
        } else {
            member.definition_path.clone()
        };
        Ok(Some((member.type_.clone(), context)))
    }
}

pub(crate) fn vue_static_index_expression_type(expression: &str) -> String {
    let expression = unwrap_vue_expression_parentheses(expression.trim());
    if expression.is_empty() {
        return String::new();
    }
    if expression.parse::<i64>().is_ok() {
        return "number".to_owned();
    }
    if !admin_type_string_literal(&expression).is_empty() {
        return "string".to_owned();
    }
    if expression.starts_with('+') || expression.starts_with('-') {
        return "number".to_owned();
    }
    for operator in ["-", "*", "/", "%", "<<", ">>", ">>>"] {
        if split_vue_top_level_operator(&expression, operator).is_some() {
            return "number".to_owned();
        }
    }
    String::new()
}

/// Callback resolving the argument of an object transform.
pub(crate) type ResolveArgument<'a> = &'a dyn Fn(&str) -> ResolvedExpression;

impl AdminComponentIndexer {
    pub(crate) fn resolve_vue_object_transform_expression_type(
        &self,
        expression: &str,
        context_path: &str,
        resolve_argument: Option<ResolveArgument<'_>>,
    ) -> ResolvedExpression {
        let Some((method, argument, segments)) = vue_static_object_transform_expression(expression)
        else {
            return not_found();
        };
        let mut context_path = context_path.to_owned();
        let mut argument_type = String::new();
        if let Some(resolve_argument) = resolve_argument {
            let (resolved, found) = resolve_argument(&argument)?;
            if found {
                argument_type = resolved.type_;
                if !resolved.context_path.is_empty() {
                    context_path = resolved.context_path;
                }
            }
        }
        let result_type =
            self.vue_object_transform_result_type(&method, &argument_type, &context_path)?;
        if result_type.is_empty() {
            return not_found();
        }
        if segments.is_empty() {
            return Ok((resolved(result_type, &context_path), true));
        }
        self.resolve_vue_static_type_chain(&result_type, &context_path, &segments, &[])
    }

    pub(crate) fn vue_object_transform_result_type(
        &self,
        method: &str,
        argument_type: &str,
        context_path: &str,
    ) -> IndexResult<String> {
        match method {
            "keys" => Ok("Array<string>".to_owned()),
            "values" | "entries" => {
                let mut value_type = vue_iterable_element_type(argument_type);
                if value_type.is_empty() && !argument_type.is_empty() {
                    let shape = self.resolve_vue_type(argument_type, context_path, &[])?;
                    for member in &shape.members {
                        value_type = merge_vue_types(&[&value_type, &member.type_]);
                    }
                }
                if value_type.is_empty() {
                    value_type = "unknown".to_owned();
                }
                if method == "values" {
                    return Ok(format!("Array<{value_type}>"));
                }
                Ok(format!("Array<[string, {value_type}]>"))
            }
            "fromEntries" => {
                let mut key_type = "string | number | symbol".to_owned();
                let mut value_type = "unknown".to_owned();
                let entry_type =
                    normalize_vue_iterable_type(&vue_iterable_element_type(argument_type));
                if entry_type.len() >= 2
                    && entry_type.as_bytes()[0] == b'['
                    && matching_slot_delimiter(&entry_type, 0, b'[', b']')
                        == Some(entry_type.len() - 1)
                {
                    let items = split_slot_top_level(&entry_type[1..entry_type.len() - 1], b',');
                    if items.len() == 2 {
                        key_type = items[0].trim().to_owned();
                        value_type = items[1].trim().to_owned();
                    }
                }
                Ok(format!("Record<{key_type}, {value_type}>"))
            }
            _ => Ok(String::new()),
        }
    }
}

/// A static `Object.<method>(argument)` call followed by member segments:
/// `(method, argument, segments)`.
pub(crate) fn vue_static_object_transform_expression(
    expression: &str,
) -> Option<(String, String, Vec<VueStaticExpressionSegment>)> {
    let expression = unwrap_vue_expression_parentheses(expression);
    let bytes = expression.as_bytes();
    for method in ["values", "keys", "entries", "fromEntries"] {
        let prefix = format!("Object.{method}");
        if !expression.starts_with(&prefix) {
            continue;
        }
        let mut cursor = skip_javascript_spaces_from(bytes, prefix.len());
        if cursor < bytes.len() && bytes[cursor] == b'<' {
            let close = matching_slot_delimiter(&expression, cursor, b'<', b'>')?;
            cursor = skip_javascript_spaces_from(bytes, close + 1);
        }
        if cursor >= bytes.len() || bytes[cursor] != b'(' {
            return None;
        }
        let close = matching_slot_delimiter(&expression, cursor, b'(', b')')?;
        let arguments = split_slot_top_level(&expression[cursor + 1..close], b',');
        if arguments.len() != 1 || arguments[0].trim().is_empty() {
            return None;
        }
        let (segments, end) = vue_static_expression_segments(&expression, close + 1)?;
        if !expression[end..].trim().is_empty() {
            return None;
        }
        return Some((method.to_owned(), arguments[0].trim().to_owned(), segments));
    }
    None
}

impl AdminComponentIndexer {
    /// Specializes statically known collection callbacks before falling back
    /// to the indexed method signature.
    pub(crate) fn resolve_vue_static_call_type(
        &self,
        receiver_type: &str,
        member: &TwigVueMember,
        segment: &VueStaticExpressionSegment,
        context_path: &str,
    ) -> IndexResult<Option<String>> {
        if segment.name == "map" {
            let element_type = vue_iterable_element_type(receiver_type);
            if !element_type.is_empty()
                && let Some(result_type) = self.resolve_vue_collection_callback_type(
                    &segment.arguments,
                    &element_type,
                    context_path,
                )?
                && !result_type.is_empty()
            {
                return Ok(Some(format!("Array<{result_type}>")));
            }
        }
        if segment.name == "then" {
            // A type other than a promise awaits to itself.
            let value_type = vue_awaited_type(receiver_type);
            if value_type != receiver_type.trim()
                && let Some(result_type) = self.resolve_vue_collection_callback_type(
                    &segment.arguments,
                    &value_type,
                    context_path,
                )?
                && !result_type.is_empty()
            {
                return Ok(Some(format!("Promise<{}>", vue_awaited_type(&result_type))));
            }
        }
        let result_type = vue_callable_return_type(&member.type_);
        Ok((!result_type.is_empty()).then_some(result_type))
    }

    pub(crate) fn resolve_vue_collection_callback_type(
        &self,
        arguments: &str,
        element_type: &str,
        context_path: &str,
    ) -> IndexResult<Option<String>> {
        let parts = split_slot_top_level(arguments, b',');
        let Some(first) = parts.first() else {
            return Ok(None);
        };
        let Some((parameter, body, declared_return)) = vue_static_arrow_callback(first) else {
            return Ok(None);
        };
        if parameter.is_empty() || body.is_empty() {
            return Ok(None);
        }
        let (result_type, resolved) =
            self.resolve_vue_bound_expression_type(&body, &parameter, element_type, context_path)?;
        if resolved && !result_type.is_empty() {
            return Ok(Some(result_type));
        }
        if !declared_return.is_empty() {
            return Ok(Some(declared_return));
        }
        Ok(None)
    }
}

/// A single-parameter arrow callback: `(parameter, body, declared_return)`.
pub(crate) fn vue_static_arrow_callback(value: &str) -> Option<(String, String, String)> {
    let value = value.trim();
    let arrow = index_vue_top_level_operator(value, "=>")?;
    let mut header = value[..arrow].trim();
    if let Some(rest) = header.strip_prefix("async ") {
        header = rest.trim();
    }
    if header.is_empty() {
        return None;
    }
    let mut declared_return = String::new();
    let mut parameters = header;
    if header.starts_with('(') {
        let close = matching_slot_delimiter(header, 0, b'(', b')')?;
        parameters = &header[1..close];
        let suffix = header[close + 1..].trim();
        if let Some(rest) = suffix.strip_prefix(':') {
            declared_return = rest.trim().to_owned();
        } else if !suffix.is_empty() {
            return None;
        }
    }
    let parameter_parts = split_slot_top_level(parameters, b',');
    let first = parameter_parts.first()?;
    let mut parameter = first.trim();
    if let Some(equals) = index_slot_top_level(parameter, b'=') {
        parameter = parameter[..equals].trim();
    }
    if let Some(colon) = index_slot_top_level(parameter, b':') {
        parameter = parameter[..colon].trim();
    }
    let parameter = parameter.strip_suffix('?').unwrap_or(parameter);
    if !is_slot_identifier(parameter) {
        return None;
    }
    let mut body = trim_vue_source_expression(&value[arrow + 2..]);
    if body.starts_with('{') {
        let parsed = swlsp_parser_js::parse(&format!("const __callback = {value};"));
        let arrows = jsquery::nodes(&parsed.root(), &[jssyntax::JS_ARROW_FUNCTION]);
        if arrows.len() != 1 {
            return None;
        }
        body = vue_method_return_expression(&arrows[0]);
    }
    if body.is_empty() {
        return None;
    }
    Some((parameter.to_owned(), body, declared_return))
}

impl AdminComponentIndexer {
    /// The type of `expression` and whether it was found.
    pub(crate) fn resolve_vue_bound_expression_type(
        &self,
        expression: &str,
        parameter: &str,
        parameter_type: &str,
        context_path: &str,
    ) -> IndexResult<(String, bool)> {
        let expression = unwrap_vue_expression_parentheses(expression);
        if expression.is_empty() {
            return Ok((String::new(), false));
        }
        let asserted = vue_type_assertion(&expression);
        if !asserted.is_empty() {
            return Ok((asserted, true));
        }
        if let Some((left, right)) = split_vue_top_level_operator(&expression, "??") {
            let (left_type, left_found) = self.resolve_vue_bound_expression_type(
                &left,
                parameter,
                parameter_type,
                context_path,
            )?;
            let (right_type, right_found) = self.resolve_vue_bound_expression_type(
                &right,
                parameter,
                parameter_type,
                context_path,
            )?;
            if !left_found {
                // The left type is then where its chain stopped, not the
                // value: only the default is known.
                return Ok((right_type, right_found));
            }
            return Ok((merge_vue_nullish_types(&left_type, &right_type), true));
        }
        if let Some((left, right)) = split_vue_top_level_operator(&expression, "||") {
            let (left_type, left_found) = self.resolve_vue_bound_expression_type(
                &left,
                parameter,
                parameter_type,
                context_path,
            )?;
            let (right_type, right_found) = self.resolve_vue_bound_expression_type(
                &right,
                parameter,
                parameter_type,
                context_path,
            )?;
            return Ok((
                merge_vue_types(&[&left_type, &right_type]),
                left_found || right_found,
            ));
        }
        if let Some(literal) = javascript_literal(&expression) {
            let type_ = literal_type(&literal, &mut |value| {
                let (type_, found) = self.resolve_vue_bound_expression_type(
                    value,
                    parameter,
                    parameter_type,
                    context_path,
                )?;
                Ok(if found { type_ } else { String::new() })
            })?;
            return Ok((type_, true));
        }
        if expression.starts_with(parameter)
            && (expression.len() == parameter.len()
                || !is_vue_identifier_part(expression.as_bytes()[parameter.len()]))
        {
            if expression.len() == parameter.len() {
                return Ok((parameter_type.to_owned(), true));
            }
            if let Some((segments, end)) =
                vue_static_expression_segments(&expression, parameter.len())
                && expression[end..].trim().is_empty()
            {
                let (resolved, found) = self.resolve_vue_static_type_chain(
                    parameter_type,
                    context_path,
                    &segments,
                    &[],
                )?;
                return Ok((resolved.type_, found));
            }
        }
        let inferred = vue_expression_text_type(&expression, None);
        if !inferred.is_empty() {
            return Ok((inferred, true));
        }
        Ok((String::new(), false))
    }
}

/// The type of a literal whose values have the types `resolve` returns, which
/// are empty when unknown.
pub(crate) fn literal_type(
    literal: &JavaScriptLiteral,
    resolve: &mut dyn FnMut(&str) -> IndexResult<String>,
) -> IndexResult<String> {
    match literal {
        JavaScriptLiteral::Array(items) => {
            let mut item_type = String::new();
            for item in items {
                let type_ = match item.strip_prefix("...") {
                    Some(list) => {
                        vue_iterable_element_type(&without_vue_nullish_type(&resolve(list)?))
                    }
                    None => resolve(item)?,
                };
                item_type = merge_vue_types(&[&item_type, &type_]);
            }
            Ok(if item_type.is_empty() {
                "Array".to_owned()
            } else {
                format!("Array<{item_type}>")
            })
        }
        JavaScriptLiteral::Object(entries) => {
            let mut fields = Vec::new();
            let mut parts = Vec::new();
            let mut unknown_spread = false;
            for (name, value) in entries {
                let mut type_ = resolve(value)?;
                if name.is_empty() {
                    if type_.is_empty() {
                        unknown_spread = true;
                    } else {
                        parts.push(type_);
                    }
                    continue;
                }
                if type_.is_empty() {
                    type_ = "unknown".to_owned();
                }
                if is_static_vue_identifier(name) {
                    fields.push(format!("{name}: {type_}"));
                } else {
                    fields.push(format!("'{}': {type_}", name.replace('\'', "\\'")));
                }
            }
            if !fields.is_empty() {
                if unknown_spread {
                    // There are more fields than these.
                    fields.push("[key: string]: unknown".to_owned());
                }
                parts.push(format!("{{ {} }}", fields.join("; ")));
            }
            Ok(if parts.is_empty() {
                "Object".to_owned()
            } else {
                parts.join(" & ")
            })
        }
    }
}
