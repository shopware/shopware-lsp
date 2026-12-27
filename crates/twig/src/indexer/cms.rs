//! Shopware selects a tagged CMS resolver by getType(). Only the data
//! written in enrich() needs extracting here. PHP already indexes returns,
//! class constants and the declaring class of inherited methods.
use super::{Records, TwigIndexer, read, write};
use crate::extension_parser::method_named;
use crate::macros::direct_child;
use crate::{PhpAccessResolver, TemplateReferenceKind};
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};
use swlsp_parser_php::{
    query,
    syntax::{PHP_EXPRESSION_STATEMENT, PHP_MEMBER_CALL, PHP_VARIABLE},
};
use swlsp_parser_twig::syntax::{TWIG_LITERAL_NAME, TWIG_MACRO, TWIG_OPERAND};
use swlsp_php::DocumentTypeExt as _;
use swlsp_php::NameResolver;
use swlsp_php_resolver::MemberResolver;
use swlsp_php_semantic::{Document, Snapshot};
use swlsp_php_types::{Kind, Type};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt as _};

const SLOT: &str = r"Shopware\Core\Content\Cms\Aggregate\CmsSlot\CmsSlotEntity";
const TAG: &str = "shopware.cms.data_resolver";

/// Keep the method identity when a loader supplies the data. Its return
/// type can change independently of the resolver, or be indexed later.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum DataSource {
    Object(String),
    Method { receiver: String, name: String },
}

impl DataSource {
    fn resolve(&self, snapshot: &Snapshot) -> Option<Type> {
        match self {
            Self::Object(class) => Some(Type::named(class, vec![])),
            Self::Method { receiver, name } => {
                let methods =
                    MemberResolver::new(snapshot).methods(&Type::named(receiver, vec![]), name);
                let [method] = methods.as_slice() else {
                    return None;
                };
                (method.ty.kind() == Kind::Object && !method.ty.name().is_empty())
                    .then(|| method.ty.clone())
            }
        }
    }

    fn extract(method: &SyntaxNode, argument: &SyntaxNode, document: &Document) -> Option<Self> {
        let value = if argument.kind() == PHP_VARIABLE {
            local_initializer(method, argument)
        } else {
            Some(argument.clone())
        };
        if let Some(call) = value.filter(|expr| expr.kind() == PHP_MEMBER_CALL) {
            let ty = document.type_of(&query::call_receiver(&call)?).ty;
            if ty.kind() == Kind::Object && !ty.name().is_empty() {
                return Some(Self::Method {
                    receiver: ty.name().to_owned(),
                    name: query::call_method_name(&call),
                });
            }
        }
        let ty = document.type_of(argument).ty;
        (ty.kind() == Kind::Object && !ty.name().is_empty())
            .then(|| Self::Object(ty.name().to_owned()))
    }
}

/// Follow a single assignment in the same block. For other control flow
/// leave the decision to the PHP analyzer's type at the call site.
pub(super) fn local_initializer(method: &SyntaxNode, argument: &SyntaxNode) -> Option<SyntaxNode> {
    let name = query::variable_key(argument);
    let block = query::ancestor_or_self(argument, &[PHP_EXPRESSION_STATEMENT])?.parent()?;
    let mut writes = query::nodes(method, &[PHP_VARIABLE])
        .into_iter()
        .filter(|v| {
            v.text_range().start() < argument.text_range().start()
                && query::variable_key(v) == name
                && query::variable_is_write(v)
                && query::function_like_at(v).as_ref() == Some(method)
        });
    let statement = query::ancestor_or_self(&writes.next()?, &[PHP_EXPRESSION_STATEMENT])?;
    if writes.next().is_some() || statement.parent()? != block {
        return None;
    }
    let (target, value) = query::simple_assignment(&statement)?;
    (target == name).then_some(value)
}

pub(super) fn data_sources(root: &SyntaxNode, document: &Document) -> Records<DataSource> {
    let names = NameResolver::new(root);
    query::classes(root)
        .into_iter()
        .filter_map(|class| {
            let method = method_named(&class, "enrich")?;
            let first = query::parameters(&method).next()?;
            if names.resolve(&query::parameter_type(&first)) != SLOT {
                return None;
            }
            let target = format!("{}->setData", query::parameter_name(&first));
            let mut data = None;
            for call in query::calls(&method, &[&target]) {
                if query::function_like_at(&call).as_ref() != Some(&method) {
                    continue;
                }
                let argument = query::argument_expression(&call, 0)?;
                let source = DataSource::extract(&method, &argument, document)?;
                if data.as_ref().is_some_and(|previous| previous != &source) {
                    return None;
                }
                data = Some(source);
            }
            Some((
                names
                    .resolve(&query::class_name(&class))
                    .to_ascii_lowercase(),
                data?,
            ))
        })
        .collect()
}

#[derive(Clone)]
struct Element {
    resolver: String,
    data: Option<Type>,
}

#[derive(Default)]
pub(super) struct Elements {
    snapshot: Weak<Snapshot>,
    services: u64,
    data: u64,
    by_type: BTreeMap<String, Option<Element>>,
}

fn element_name(snapshot: &Snapshot, class: &Type) -> Option<String> {
    let resolver = MemberResolver::new(snapshot);
    let methods = resolver.methods(class, "getType");
    let [method] = methods.as_slice() else {
        return None;
    };
    match (
        method.symbol.literal_returns(),
        method.symbol.constant_returns(),
    ) {
        ([literal], []) if literal.ty.kind() == Kind::LiteralString => {
            Some(literal.value.to_string())
        }
        ([], [constant]) => {
            let owner = snapshot.symbol(method.symbol.container.as_str())?;
            let receiver = match constant.receiver.as_str() {
                "self" => owner.fully_qualified.as_str(),
                "static" => class.name(),
                "parent" => owner.extends().first()?.as_str(),
                name => name,
            };
            let values = resolver.constants(&Type::named(receiver, vec![]), &constant.name);
            let [value] = values.as_slice() else {
                return None;
            };
            (value.symbol.ty.kind() == Kind::LiteralString)
                .then(|| value.symbol.ty.name().to_owned())
        }
        _ => None,
    }
}

impl TwigIndexer {
    fn cms_element(&self, snapshot: &Arc<Snapshot>, name: &str) -> Option<Element> {
        let services = self.service_index()?;
        let generation = Arc::downgrade(snapshot);
        let service_revision = services.revision();
        let data_revision = self.cms_data.revision();
        {
            let cache = read(&self.cms_elements);
            if cache.snapshot.ptr_eq(&generation)
                && cache.services == service_revision
                && cache.data == data_revision
            {
                return cache.by_type.get(name)?.clone();
            }
        }
        let mut by_type = BTreeMap::new();
        for id in services.services_by_tag(TAG).ok()? {
            let Some(service) = services.service_by_id(&id).ok()? else {
                continue;
            };
            let class = Type::named(&service.class, vec![]);
            let Some(key) = element_name(snapshot, &class) else {
                continue;
            };
            let element = Element {
                data: self.data_type(snapshot, &class),
                resolver: service.class,
            };
            // Without the runtime service order, competing resolvers are ambiguous.
            by_type
                .entry(key)
                .and_modify(|current: &mut Option<Element>| {
                    if current
                        .as_ref()
                        .is_some_and(|e| e.resolver != element.resolver)
                    {
                        *current = None;
                    }
                })
                .or_insert(Some(element));
        }
        let result = by_type.get(name).cloned().flatten();
        *write(&self.cms_elements) = Elements {
            snapshot: generation,
            services: service_revision,
            data: data_revision,
            by_type,
        };
        result
    }

    fn data_type(&self, snapshot: &Snapshot, class: &Type) -> Option<Type> {
        let methods = MemberResolver::new(snapshot).methods(class, "enrich");
        let [method] = methods.as_slice() else {
            return None;
        };
        let owner = snapshot.symbol(method.symbol.container.as_str())?;
        let values = self
            .cms_data
            .get_values(&owner.fully_qualified.to_ascii_lowercase())
            .ok()?;
        let [data] = values.as_slice() else {
            return None;
        };
        data.resolve(snapshot)
    }
}

impl PhpAccessResolver<'_> {
    pub(crate) fn cms_element_name(&self, path: &str) -> Option<String> {
        if !path.contains("cms-element-") {
            return None;
        }
        for name in self.template_names(path) {
            if let Some(kind) = crate::path::without_bundle(&name)
                .strip_prefix("storefront/element/cms-element-")
                .and_then(|n| n.strip_suffix(".html.twig"))
            {
                return Some(kind.to_owned());
            }
        }
        None
    }

    fn cms_element(&self, path: &str) -> Option<Element> {
        self.twig?
            .cms_element(self.snapshot(), &self.cms_element_name(path)?)
    }

    pub(crate) fn cms_slot_type(&self, path: &str, name: &str) -> Option<Type> {
        if name == "block" {
            return self.cms_block_type(path);
        }
        if name != "element" {
            return None;
        }
        if self.cms_element(path).is_none() {
            self.config_for(path)?;
        }
        // CMS dispatch supplies a slot. An explicit include can supply a
        // conflicting hash, as Shopware does for its cross-selling slider.
        if !self.lenient {
            let sites = self
                .twig?
                .callers_for(&self.template_names(path), self.live, false)
                .ok()?;
            if sites.iter().any(|site| {
                matches!(
                    site.kind,
                    TemplateReferenceKind::Include | TemplateReferenceKind::Embed
                )
            }) {
                return Some(Type::unknown());
            }
        }
        Some(Type::named(SLOT, vec![]))
    }

    /// Fallback for projects without the PHP definition of getSlot().
    pub(crate) fn cms_get_slot_type(
        &self,
        path: &str,
        root: &SyntaxNode,
        call: &SyntaxNode,
    ) -> Option<Type> {
        self.slot_call(path, root, call)?.slot()?;
        Some(Type::nullable(Type::named(SLOT, vec![])))
    }

    /// Specialize the dispatched element or a known block slot default.
    /// Returns the resolver class and the object it writes to the slot.
    pub fn cms_data_for_slot(
        &self,
        path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
        receiver: &Type,
    ) -> Option<(String, Type)> {
        let name = self.slot_element_name(path, root, accessor, receiver)?;
        let element = self.twig?.cms_element(self.snapshot(), &name)?;
        Some((element.resolver, element.data?))
    }

    pub(crate) fn slot_element_name(
        &self,
        path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
        receiver: &Type,
    ) -> Option<String> {
        if crate::cms_config::unwrap_nullable(receiver).is_some_and(|ty| ty.name() == SLOT) {
            return self.guarded_element(root, accessor, || {
                if let Some(slot) = self.block_slot_receiver(path, root, accessor) {
                    return Some(slot.slot()?.element.clone());
                }
                self.dispatched_element_name(path, root, accessor)
            });
        }
        None
    }

    fn dispatched_element_name(
        &self,
        path: &str,
        root: &SyntaxNode,
        accessor: &SyntaxNode,
    ) -> Option<String> {
        let value = direct_child(&direct_child(accessor, TWIG_OPERAND)?, TWIG_LITERAL_NAME)?;
        if value.text_string().trim() != "element"
            || value.ancestors().any(|n| n.kind() == TWIG_MACRO)
            || self
                .loop_variable_type(path, root, &value, "element")
                .is_some()
            || self
                .local_name_type(path, root, &value, "element")
                .is_some()
        {
            return None;
        }
        self.cms_element_name(path)
    }
}
