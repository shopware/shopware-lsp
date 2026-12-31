//! Members behind a component member, a store or a variable, such as
//! `this.product.name`, `Store.get('swOrder').order.id` and `product.name`.

use crate::*;

/// The member access at a JavaScript node.
#[derive(Clone, Debug, Default)]
pub struct JavascriptMemberAccess {
    /// The accessed name; empty for an incomplete `this.product.`.
    pub name: String,
    pub receiver_type: String,
    /// What the receiver offers.
    pub members: Vec<TwigVueMember>,
}

impl JavascriptMemberAccess {
    pub fn member(&self) -> Option<&TwigVueMember> {
        self.members.iter().find(|member| member.name == self.name)
    }
}

/// The receiver and the name of the member access at `node`. `None` when
/// `node` belongs to the receiver.
fn member_access(node: &SyntaxNode) -> Option<(SyntaxNode, String, String)> {
    let member = jsquery::member_expression_at(node)?;
    let first = member.children().next()?;
    if *node != member && javascript_node_within(node, &first) {
        return None;
    }
    let text = javascript_trimmed_node_text(&member);
    let receiver = javascript_trimmed_node_text(&first);
    let rest = text.strip_prefix(receiver.as_str())?.trim_start();
    let name = rest
        .strip_prefix("?.")
        .or_else(|| rest.strip_prefix('.'))?
        .trim();
    name.bytes()
        .all(is_vue_identifier_part)
        .then(|| (first, receiver, name.to_owned()))
}

/// How many variables are followed (`const media = product.media`).
const MAX_VARIABLES: usize = 5;

impl AdminComponentIndexer {
    /// The member access at `node` in the script `path` when the type of its
    /// receiver is known. `None` for a direct `this.member` of a component.
    pub fn resolve_member_access(
        &self,
        path: &str,
        node: &SyntaxNode,
    ) -> IndexResult<Option<JavascriptMemberAccess>> {
        let Some((node, receiver, name)) = member_access(node) else {
            return Ok(None);
        };
        let mut result = JavascriptMemberAccess {
            name,
            ..Default::default()
        };
        if receiver == "this" && enclosing_javascript_store(&node).is_none() {
            let Some((class, members)) = self.class_instance(path, &node)? else {
                return Ok(None);
            };
            result.receiver_type = class;
            result.members = members;
            return Ok((!result.members.is_empty()).then_some(result));
        }
        for resolved in self.javascript_expression_types(path, &node, &receiver, MAX_VARIABLES)? {
            let shape = self.resolve_vue_type(&resolved.type_, &resolved.context_path, &[])?;
            result.members = merge_twig_vue_members(&result.members, &shape.members);
            if result.receiver_type.is_empty() {
                result.receiver_type = resolved.type_;
            }
        }
        for member in &mut result.members {
            // Completing a service would analyze a controller per method.
            member.type_ = if member.name == result.name {
                self.with_api_responses(&member.type_)?.type_
            } else {
                without_api_responses(&member.type_)
            };
        }
        Ok((!result.members.is_empty()).then_some(result))
    }

    /// The types `expression` has at `node`: one for each component the
    /// script defines, as a rule a single one.
    fn javascript_expression_types(
        &self,
        path: &str,
        node: &SyntaxNode,
        expression: &str,
        variables: usize,
    ) -> IndexResult<Vec<ResolvedVueExpressionType>> {
        let expression = trim_vue_source_expression(expression);
        let resolved = |type_: String| {
            vec![ResolvedVueExpressionType {
                type_,
                context_path: path.to_owned(),
                ..Default::default()
            }]
        };
        let asserted = vue_type_assertion(&expression);
        if !asserted.is_empty() {
            return Ok(resolved(asserted));
        }
        if let Some((when_true, when_false)) = conditional_values(&expression) {
            let mut types = self.javascript_expression_types(path, node, &when_true, variables)?;
            types.extend(self.javascript_expression_types(path, node, &when_false, variables)?);
            types.retain(|resolved| !matches!(resolved.type_.as_str(), "null" | "undefined"));
            return Ok(types);
        }
        for operator in ["??", "||"] {
            if let Some((left, right)) = split_vue_top_level_operator(&expression, operator) {
                let left = self.javascript_expression_types(path, node, &left, variables)?;
                if !left.is_empty() {
                    return Ok(left);
                }
                return self.javascript_expression_types(path, node, &right, variables);
            }
        }
        if let Some(literal) = javascript_literal(&expression) {
            let type_ = literal_type(&literal, &mut |value| {
                let values = self.javascript_expression_types(path, node, value, variables)?;
                let types: Vec<&str> = values.iter().map(|value| value.type_.as_str()).collect();
                Ok(merge_vue_types(&types))
            })?;
            return Ok(resolved(type_));
        }
        let (awaited, chain) = match expression.strip_prefix("await ") {
            Some(rest) => (true, rest.trim()),
            None => (false, expression.as_str()),
        };
        if let Some((method, argument, segments)) = vue_static_object_transform_expression(chain) {
            // `Object.values(list)`
            let mut bases = Vec::new();
            for base in self.javascript_expression_types(path, node, &argument, variables)? {
                bases.push(ResolvedVueExpressionType {
                    type_: self.vue_object_transform_result_type(
                        &method,
                        &base.type_,
                        &base.context_path,
                    )?,
                    ..base
                });
            }
            if bases.is_empty() {
                let type_ = self.vue_object_transform_result_type(&method, "", path)?;
                bases = resolved(type_);
            }
            return self.follow_segments(bases, &segments, awaited);
        }
        for (open, close) in [(b'(', b')'), (b'[', b']')] {
            if !chain.as_bytes().starts_with(&[open]) {
                continue;
            }
            // `(await load()).items`, `[...items].sort()`
            let Some(end) = matching_slot_delimiter(chain, 0, open, close) else {
                return Ok(Vec::new());
            };
            let inner = chain[1..end].trim();
            let inner = if open == b'(' {
                Some(inner)
            } else {
                inner
                    .strip_prefix("...")
                    .filter(|rest| index_slot_top_level(rest, b',').is_none())
            };
            let Some((segments, _)) = vue_static_expression_segments(chain, end + 1)
                .filter(|(_, end)| chain[*end..].trim().is_empty())
            else {
                return Ok(Vec::new());
            };
            let mut bases = match inner {
                Some(inner) => self.javascript_expression_types(path, node, inner, variables)?,
                None => self.component_script_expression_types(path, &chain[..=end])?,
            };
            if bases.is_empty() && open == b'[' {
                bases = resolved("Array".to_owned());
            }
            return self.follow_segments(bases, &segments, awaited);
        }
        if let Some((created, segments)) = created_member_chain(chain) {
            return self.follow_segments(resolved(created), &segments, awaited);
        }
        let root = leading_javascript_identifier(chain);
        if root == "this"
            && enclosing_javascript_store(node).is_none()
            && let Some((_, members)) = self.class_instance(path, node)?
        {
            return self.class_member_types(path, &members, chain, awaited);
        }
        let bases = if root == "this" {
            enclosing_javascript_store(node).map(|(store, _)| vec![store_type(&store, path)])
        } else {
            self.javascript_variable_types(path, node, &root, variables)?
        };
        let Some(bases) = bases else {
            let expression = with_local_store_name(node, &expression);
            return self.component_script_expression_types(path, &expression);
        };
        let Some((segments, _)) = vue_static_expression_segments(chain, root.len())
            .filter(|(_, end)| chain[*end..].trim().is_empty())
        else {
            return Ok(Vec::new());
        };
        self.follow_segments(bases, &segments, awaited)
    }

    /// The name of the class around `node` and what `this` offers in it.
    fn class_instance(
        &self,
        path: &str,
        node: &SyntaxNode,
    ) -> IndexResult<Option<(String, Vec<TwigVueMember>)>> {
        let line_index = || LineIndex::new(javascript_root(node).text_string());
        let Some(class) = enclosing_javascript_class(node, path, line_index) else {
            return Ok(None);
        };
        let mut members = Vec::new();
        for base in &class.extends {
            members = self.resolve_vue_type(base, path, &[])?.members;
        }
        members = merge_twig_vue_members(&members, &class.members);
        Ok(Some((class.name, members)))
    }

    /// The type of `this.member.a.b()` in a class with these members.
    fn class_member_types(
        &self,
        path: &str,
        members: &[TwigVueMember],
        chain: &str,
        awaited: bool,
    ) -> IndexResult<Vec<ResolvedVueExpressionType>> {
        let Some(segments) = vue_static_this_expression(chain) else {
            return Ok(Vec::new());
        };
        let Some((first, rest)) = segments.split_first() else {
            return Ok(Vec::new());
        };
        let Some(member) = members.iter().find(|member| member.name == first.name) else {
            return Ok(Vec::new());
        };
        let type_ = twig_vue_receiver_type(&member.type_, first.called).unwrap_or_default();
        if type_.is_empty() {
            return Ok(Vec::new());
        }
        let base = ResolvedVueExpressionType {
            type_,
            context_path: if member.definition_path.is_empty() {
                path.to_owned()
            } else {
                member.definition_path.clone()
            },
            ..Default::default()
        };
        self.follow_segments(vec![base], rest, awaited)
    }

    /// The types behind `.a.b()` of each base.
    fn follow_segments(
        &self,
        bases: Vec<ResolvedVueExpressionType>,
        segments: &[VueStaticExpressionSegment],
        awaited: bool,
    ) -> IndexResult<Vec<ResolvedVueExpressionType>> {
        let mut result = Vec::new();
        for base in bases {
            let (mut resolved, found) =
                self.resolve_vue_static_type_chain(&base.type_, &base.context_path, segments, &[])?;
            if found {
                if awaited {
                    resolved.type_ = vue_awaited_type(&resolved.type_);
                }
                result.push(resolved);
            }
        }
        Ok(result)
    }

    /// The types of the variable or parameter `name`; `None` when `name` is
    /// neither, and no type when nothing says what it holds.
    fn javascript_variable_types(
        &self,
        path: &str,
        node: &SyntaxNode,
        name: &str,
        variables: usize,
    ) -> IndexResult<Option<Vec<ResolvedVueExpressionType>>> {
        // `const { Store } = Shopware;` names the same registry.
        if !is_static_vue_identifier(name)
            || matches!(name, "Shopware" | "Store" | "Service" | "Application")
        {
            return Ok(None);
        }
        let scope = node.ancestors().find_map(|ancestor| {
            let (position, binding) = if matches!(
                ancestor.kind(),
                jssyntax::JS_METHOD | jssyntax::JS_FUNCTION | jssyntax::JS_ARROW_FUNCTION
            ) {
                let (position, binding) = javascript_function_parameter(&ancestor, name)?;
                (Some(position), binding)
            } else {
                (None, javascript_for_of_binding(&ancestor, name)?)
            };
            Some((ancestor, position, binding))
        });
        let variable = visible_javascript_variable(node, name, &javascript_root(node), None)
            .filter(|(_, declaration)| {
                scope
                    .as_ref()
                    .is_none_or(|(scope, ..)| javascript_node_within(declaration, scope))
            });
        let (binding, types) = if let Some((binding, declaration)) = variable {
            let types = if !binding.declared_type.is_empty() || variables == 0 {
                Vec::new()
            } else {
                self.written_types(path, node, &binding, &declaration, variables - 1)?
            };
            (binding, types)
        } else if let Some((scope, position, binding)) = scope {
            let types = if !binding.declared_type.is_empty() || variables == 0 {
                Vec::new()
            } else if let Some(position) = position {
                self.untyped_parameter_types(path, &scope, position, variables - 1)?
            } else {
                let outside = scope.parent().unwrap_or_else(|| scope.clone());
                self.javascript_expression_types(
                    path,
                    &outside,
                    &binding.initializer,
                    variables - 1,
                )?
                .into_iter()
                .map(|list| ResolvedVueExpressionType {
                    type_: vue_iterable_element_type(&without_vue_nullish_type(&list.type_)),
                    ..list
                })
                .filter(|item| !item.type_.is_empty())
                .collect()
            };
            (binding, types)
        } else {
            return Ok(None);
        };
        let types = if binding.declared_type.is_empty() {
            types
        } else {
            vec![ResolvedVueExpressionType {
                type_: binding.declared_type,
                context_path: path.to_owned(),
                ..Default::default()
            }]
        };
        if binding.source_name.is_empty() {
            return Ok(Some(types));
        }
        // `const { product } = …` reads the member of what is on the right.
        let indexed = binding
            .source_name
            .starts_with(|c: char| c.is_ascii_digit());
        let segment = if indexed {
            VueStaticExpressionSegment {
                indexed,
                index_expression: binding.source_name,
                ..Default::default()
            }
        } else {
            VueStaticExpressionSegment {
                name: binding.source_name,
                ..Default::default()
            }
        };
        self.follow_segments(types, &[segment], false).map(Some)
    }

    /// The types of the values a variable has at `node`, with what code adds
    /// to an object or a list.
    fn written_types(
        &self,
        path: &str,
        node: &SyntaxNode,
        binding: &JavaScriptVariableBinding,
        declaration: &SyntaxNode,
        variables: usize,
    ) -> IndexResult<Vec<ResolvedVueExpressionType>> {
        let writes = javascript_variable_writes(node, binding, declaration);
        // Each value can read variables with several values again.
        let variables = if writes.len() > 1 {
            variables.min(1)
        } else {
            variables
        };
        let mut result: Vec<ResolvedVueExpressionType> = Vec::new();
        for (value, written) in writes {
            let literal = binding
                .source_name
                .is_empty()
                .then(|| javascript_literal(&value))
                .flatten();
            let mut types = self.javascript_expression_types(path, &written, &value, variables)?;
            if let (Some(literal), [type_]) = (literal, types.as_mut_slice()) {
                type_.type_ = self.with_added_types(
                    path,
                    node,
                    &literal,
                    &type_.type_,
                    javascript_variable_additions(declaration, &binding.local_name),
                    variables,
                )?;
            }
            for resolved in types {
                if result.iter().all(|known| known.type_ != resolved.type_) {
                    result.push(resolved);
                }
            }
        }
        Ok(result)
    }

    fn with_added_types(
        &self,
        path: &str,
        node: &SyntaxNode,
        literal: &JavaScriptLiteral,
        type_: &str,
        additions: Vec<(String, JavaScriptVariableWrite)>,
        variables: usize,
    ) -> IndexResult<String> {
        let mut fields: Vec<(String, String)> = Vec::new();
        let mut item_type = String::new();
        for (name, (value, written)) in additions {
            // `items.push(items.|)`
            if javascript_node_within(node, &written) {
                continue;
            }
            let wanted = match literal {
                JavaScriptLiteral::Object(entries) => {
                    !name.is_empty()
                        && entries.iter().all(|(known, _)| *known != name)
                        && fields.iter().all(|(known, _)| *known != name)
                }
                JavaScriptLiteral::Array(_) => name.is_empty(),
            };
            if !wanted {
                continue;
            }
            for added in
                self.javascript_expression_types(path, &written, &value, variables.min(1))?
            {
                item_type = merge_vue_types(&[&item_type, &added.type_]);
            }
            if !name.is_empty() {
                fields.push((name, std::mem::take(&mut item_type)));
            }
        }
        match literal {
            JavaScriptLiteral::Object(_) if !fields.is_empty() => {
                let added = JavaScriptLiteral::Object(fields);
                let added = literal_type(&added, &mut |type_| Ok(type_.to_owned()))?;
                Ok(if type_ == "Object" {
                    added
                } else {
                    format!("{type_} & {added}")
                })
            }
            JavaScriptLiteral::Array(_) if !item_type.is_empty() => {
                let known = vue_iterable_element_type(type_);
                Ok(format!("Array<{}>", merge_vue_types(&[&known, &item_type])))
            }
            _ => Ok(type_.to_owned()),
        }
    }

    /// The types of a parameter without annotation: the store state Pinia
    /// passes to a getter, or what the called function passes to a callback.
    fn untyped_parameter_types(
        &self,
        path: &str,
        function: &SyntaxNode,
        position: usize,
        variables: usize,
    ) -> IndexResult<Vec<ResolvedVueExpressionType>> {
        if position == 0
            && let Some(store) = getter_store(function)
        {
            return Ok(vec![store_type(&store, path)]);
        }
        let Some((call, argument)) = callback_call(function) else {
            return Ok(Vec::new());
        };
        let Some(callee) = jsquery::call_callee(&call)
            .filter(|callee| callee.kind() == jssyntax::JS_MEMBER_EXPRESSION)
        else {
            return Ok(Vec::new());
        };
        let method = jsquery::call_method_name(&call).unwrap_or_default();
        if position == 0
            && matches!(method.as_str(), "reduce" | "reduceRight")
            && let Some(initial) = jsquery::argument_expression(&call, 1)
        {
            let initial = javascript_trimmed_node_text(&initial);
            return self.javascript_expression_types(path, &call, &initial, variables);
        }
        let callee = javascript_trimmed_node_text(&callee);
        let mut result = Vec::new();
        for callable in self.javascript_expression_types(path, &call, &callee, variables)? {
            let Some(type_) = callback_parameter_type(&callable.type_, argument, position) else {
                continue;
            };
            let type_ = match type_.as_str() {
                "unknown" => self.component_list_item_type(path, &callee)?,
                _ => type_,
            };
            if !type_.is_empty() {
                result.push(ResolvedVueExpressionType { type_, ..callable });
            }
        }
        Ok(result)
    }

    /// The shape of the items the component itself writes into the list
    /// `this.columns` of a `this.columns.map` callee.
    fn component_list_item_type(&self, path: &str, callee: &str) -> IndexResult<String> {
        let Some(segments) = vue_static_this_expression(callee) else {
            return Ok(String::new());
        };
        let [list, method] = segments.as_slice() else {
            return Ok(String::new());
        };
        if list.called || method.called {
            return Ok(String::new());
        }
        let mut fields: Vec<String> = Vec::new();
        for component in self.get_components_by_definition_path(path)? {
            let Some(member) = component.template_member(&list.name) else {
                continue;
            };
            for field in &member.element_members {
                let type_ = if field.type_.is_empty() {
                    "unknown"
                } else {
                    &field.type_
                };
                fields.push(format!("{}: {type_}", field.name));
            }
        }
        if fields.is_empty() {
            return Ok(String::new());
        }
        Ok(format!("{{ {} }}", fields.join("; ")))
    }

    fn component_script_expression_types(
        &self,
        path: &str,
        expression: &str,
    ) -> IndexResult<Vec<ResolvedVueExpressionType>> {
        let mut components = self.get_components_by_definition_path(path)?;
        if components.is_empty() {
            // A service or helper has no `this` to resolve, but stores.
            components.push(VueComponent::default());
        }
        let mut result: Vec<ResolvedVueExpressionType> = Vec::new();
        for component in &components {
            let (resolved, found) =
                self.resolve_component_expression_type(component, expression, path)?;
            if found && result.iter().all(|known| known.type_ != resolved.type_) {
                result.push(resolved);
            }
        }
        Ok(result)
    }

    /// `Store.get(MY_STORE_ID)` with the name the constant holds in the file
    /// that registers the store. Unchanged when several stores fit.
    pub(crate) fn with_store_name_constant(&self, expression: &str) -> IndexResult<Option<String>> {
        let Some((start, argument)) = store_lookup_argument(expression) else {
            return Ok(None);
        };
        let constant = argument.trim();
        if !is_static_vue_identifier(constant) {
            return Ok(None);
        }
        let mut names: Vec<String> = self
            .get_all_stores()?
            .into_iter()
            .filter(|store| store.name_constant == constant)
            .map(|store| store.name)
            .collect();
        names.sort();
        names.dedup();
        let [name] = names.as_slice() else {
            return Ok(None);
        };
        Ok(Some(format!(
            "{}'{name}'{}",
            &expression[..start],
            &expression[start + argument.len()..]
        )))
    }
}

/// The call that receives `function`, and the position of the argument.
fn callback_call(function: &SyntaxNode) -> Option<(SyntaxNode, usize)> {
    let argument = function.parent()?;
    let call = argument.parent()?.parent()?;
    if argument.kind() != jssyntax::JS_ARGUMENT || call.kind() != jssyntax::JS_CALL_EXPRESSION {
        return None;
    }
    let position = jsquery::iter_arguments(&call).position(|candidate| candidate == argument)?;
    Some((call, position))
}

/// What the callback at `argument` of a function typed `callable` gets as its
/// parameter `position`.
fn callback_parameter_type(callable: &str, argument: usize, position: usize) -> Option<String> {
    let parameter_type = |signature: &str, position: usize| {
        let (parameters, _) = vue_callable_signature(signature)?;
        let parameter = parameters.get(position)?;
        let colon = index_slot_top_level(parameter, b':')?;
        let name = parameter[..colon].trim();
        (!name.starts_with("...")).then(|| parameter[colon + 1..].trim().to_owned())
    };
    let callback = parameter_type(&without_vue_nullish_type(callable), argument)?;
    parameter_type(&callback, position)
}

fn store_type(name: &str, path: &str) -> ResolvedVueExpressionType {
    ResolvedVueExpressionType {
        type_: format!("AdminStore<'{name}'>"),
        context_path: path.to_owned(),
        ..Default::default()
    }
}

/// The store `function` is a getter of.
fn getter_store(function: &SyntaxNode) -> Option<String> {
    let (store, options) = enclosing_javascript_store(function)?;
    let getters = jsquery::property_value(&jsquery::property(&options, "getters")?)?;
    let property = if function.kind() == jssyntax::JS_METHOD {
        function.clone()
    } else {
        function.parent()?
    };
    (property.parent()? == getters).then_some(store)
}
