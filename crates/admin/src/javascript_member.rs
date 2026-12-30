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
        if receiver == "this" && enclosing_javascript_store(&node).is_none() {
            return Ok(None);
        }
        let mut result = JavascriptMemberAccess {
            name,
            ..Default::default()
        };
        for resolved in self.javascript_expression_types(path, &node, &receiver, MAX_VARIABLES)? {
            let shape = self.resolve_vue_type(&resolved.type_, &resolved.context_path, &[])?;
            result.members = merge_twig_vue_members(&result.members, &shape.members);
            if result.receiver_type.is_empty() {
                result.receiver_type = resolved.type_;
            }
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
        let (awaited, chain) = match expression.strip_prefix("await ") {
            Some(rest) => (true, rest.trim()),
            None => (false, expression.as_str()),
        };
        let root = leading_javascript_identifier(chain);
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
        let mut result = Vec::new();
        for base in bases {
            let (mut resolved, found) = self.resolve_vue_static_type_chain(
                &base.type_,
                &base.context_path,
                &segments,
                &[],
            )?;
            if found {
                if awaited {
                    resolved.type_ = vue_awaited_type(&resolved.type_);
                }
                result.push(resolved);
            }
        }
        Ok(result)
    }

    /// The types of the constant or parameter `name`; `None` when `name` is
    /// neither, and no type when nothing says what it holds.
    fn javascript_variable_types(
        &self,
        path: &str,
        node: &SyntaxNode,
        name: &str,
        variables: usize,
    ) -> IndexResult<Option<Vec<ResolvedVueExpressionType>>> {
        // `const { Store } = Shopware;` names the same store registry.
        if !is_static_vue_identifier(name) || matches!(name, "Shopware" | "Store") {
            return Ok(None);
        }
        let (binding, types) = if let Some((binding, declaration)) =
            visible_javascript_constant(node, name, &javascript_root(node), None)
        {
            let types = if !binding.declared_type.is_empty() || variables == 0 {
                Vec::new()
            } else {
                self.javascript_expression_types(
                    path,
                    &declaration,
                    &binding.initializer,
                    variables - 1,
                )?
            };
            (binding, types)
        } else if let Some((function, position, binding)) = node.ancestors().find_map(|ancestor| {
            let (position, binding) = matches!(
                ancestor.kind(),
                jssyntax::JS_METHOD | jssyntax::JS_FUNCTION | jssyntax::JS_ARROW_FUNCTION
            )
            .then(|| javascript_function_parameter(&ancestor, name))??;
            Some((ancestor, position, binding))
        }) {
            // Pinia passes the store state to a getter.
            let types = (position == 0)
                .then(|| getter_store(&function))
                .flatten()
                .map(|store| vec![store_type(&store, path)])
                .unwrap_or_default();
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
        let segment = VueStaticExpressionSegment {
            name: binding.source_name,
            ..Default::default()
        };
        let mut members = Vec::new();
        for type_ in types {
            let (resolved, found) = self.resolve_vue_static_type_chain(
                &type_.type_,
                &type_.context_path,
                std::slice::from_ref(&segment),
                &[],
            )?;
            if found {
                members.push(resolved);
            }
        }
        Ok(Some(members))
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
