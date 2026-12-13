//! Whole-document JavaScript query index.

use std::sync::OnceLock;

use crate::*;

/// Precomputed name metadata for one `JS_CALL_EXPRESSION` in a document.
#[derive(Clone, Debug)]
pub(crate) struct CallInfo {
    pub(crate) node: SyntaxNode,
    pub(crate) name: Option<String>,
    pub(crate) method: Option<String>,
}

struct CallIndex {
    calls: Vec<CallInfo>,
    by_range: HashMap<TextRange, usize>,
}

/// The immutable whole-tree query index used by diagnostics which inspect
/// several JavaScript relationships in one document. Single-position
/// features keep using the standalone helpers (`None` analysis).
pub struct JavaScriptDocumentAnalysis {
    index: jsquery::NodeIndex,
    variable_bindings: HashMap<SyntaxNode, HashMap<String, JavaScriptVariableBinding>>,
    const_initializers: HashMap<SyntaxNode, (String, String)>,
    call_index: OnceLock<CallIndex>,
}

impl JavaScriptDocumentAnalysis {
    pub fn new(root: &SyntaxNode) -> Self {
        Self::new_with_source(root, None)
    }

    /// Like [`Self::new`], slicing `source` directly instead of materializing
    /// `text_string()` for every variable declaration.
    pub(crate) fn new_with_source(root: &SyntaxNode, source: Option<&str>) -> Self {
        let index = jsquery::NodeIndex::new(root);
        let mut variable_bindings = HashMap::new();
        let mut const_initializers = HashMap::new();
        for declaration in index.nodes_of_kind(jssyntax::JS_VARIABLE_DECLARATION) {
            let owned;
            let text = match source.and_then(|source| {
                let range = declaration.text_range();
                source.get(usize::from(range.start())..usize::from(range.end()))
            }) {
                Some(slice) => slice,
                None => {
                    owned = declaration.text_string();
                    owned.as_str()
                }
            };
            let bindings = javascript_variable_bindings(text);
            if !bindings.is_empty() {
                let by_name: HashMap<String, JavaScriptVariableBinding> = bindings
                    .into_iter()
                    .map(|binding| (binding.local_name.clone(), binding))
                    .collect();
                variable_bindings.insert(declaration.clone(), by_name);
            }
            if let Some(initializer) = direct_component_const_initializer(text) {
                const_initializers.insert(declaration.clone(), initializer);
            }
        }
        Self {
            index,
            variable_bindings,
            const_initializers,
            call_index: OnceLock::new(),
        }
    }

    fn calls_cached(&self) -> &CallIndex {
        self.call_index.get_or_init(|| {
            let raw = self.index.nodes_of_kind(jssyntax::JS_CALL_EXPRESSION);
            let mut calls = Vec::with_capacity(raw.len());
            let mut by_range = HashMap::with_capacity(raw.len());
            for (index, node) in raw.iter().enumerate() {
                let name = jsquery::call_name(node);
                let method = jsquery::call_method_name(node);
                by_range.insert(node.text_range(), index);
                calls.push(CallInfo {
                    node: node.clone(),
                    name,
                    method,
                });
            }
            CallIndex { calls, by_range }
        })
    }

    pub(crate) fn call_infos(&self) -> &[CallInfo] {
        &self.calls_cached().calls
    }

    pub(crate) fn call_info(&self, call: &SyntaxNode) -> Option<&CallInfo> {
        let cached = self.calls_cached();
        let &index = cached.by_range.get(&call.text_range())?;
        cached.calls.get(index)
    }

    pub(crate) fn nodes_of_kind(&self, kind: Kind) -> &[SyntaxNode] {
        self.index.nodes_of_kind(kind)
    }

    pub(crate) fn variable_binding(
        &self,
        declaration: &SyntaxNode,
        name: &str,
    ) -> Option<&JavaScriptVariableBinding> {
        self.variable_bindings.get(declaration)?.get(name)
    }

    /// The `(name, expression)` of a direct `const` initializer.
    pub(crate) fn const_initializer(&self, declaration: &SyntaxNode) -> Option<(String, String)> {
        self.const_initializers.get(declaration).cloned()
    }

    pub fn nodes(&self, kinds: &[Kind]) -> Vec<SyntaxNode> {
        self.index.nodes(kinds)
    }

    pub fn calls(&self, names: &[&str]) -> Vec<SyntaxNode> {
        self.index.calls(names)
    }

    pub fn iterate_calls<'s>(
        &'s self,
        names: &'s [&'s str],
    ) -> impl Iterator<Item = &'s SyntaxNode> + 's {
        self.index.iter_calls(names)
    }

    pub fn shopware_utils_member(&self, node: &SyntaxNode) -> Option<(Vec<String>, String)> {
        javascript_shopware_utils_member_impl(node, Some(self))
    }

    pub fn shopware_utils_member_name_node(&self, node: &SyntaxNode) -> Option<SyntaxNode> {
        javascript_shopware_utils_member_name_node_impl(node, Some(self))
    }

    /// The `(operation, event name)` of a Shopware event-bus call.
    pub fn shopware_event_bus_event_at(&self, node: &SyntaxNode) -> Option<(String, String)> {
        javascript_shopware_event_bus_event_at_impl(node, Some(self))
    }

    pub fn application_container_member(&self, node: &SyntaxNode) -> Option<(String, String)> {
        javascript_application_container_member_impl(node, Some(self))
    }

    pub fn application_container_member_name_node(&self, node: &SyntaxNode) -> Option<SyntaxNode> {
        javascript_application_container_member_name_node_impl(node, Some(self))
    }
}
