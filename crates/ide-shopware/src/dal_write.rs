//! Rows written as array literals in PHP: `$repository->create([[...]])`.
use std::collections::BTreeMap;
use std::sync::Arc;

use swlsp_lsp::{Context, TextDocument};
use swlsp_parser_php::{query as php, syntax::*};
use swlsp_php_resolver::NameContext;
use swlsp_shopware_dal::{Definition, association_target};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use crate::dal_criteria::{Catalog, Snapshot};
use crate::diagnostics::common::{local_call_argument, unwrap_php_parentheses};
use crate::php_repository::RepositoryResolver;

/// Shared prefilter for analysis and refreshes after definition edits.
pub(crate) fn has_write_calls(source: &str) -> bool {
    source.contains("epository")
        && ["create", "upsert", "update"]
            .iter()
            .any(|method| source.contains(method))
}

#[derive(Clone)]
pub(crate) struct PhpWriter {
    pub catalog: Arc<Catalog>,
    pub repositories: Arc<RepositoryResolver>,
    pub versions: swlsp_shopware::SupportedVersions,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Method {
    Create,
    Upsert,
    Update,
}

/// One row of a `create()` or `upsert()` call. All its keys are known,
/// its values can be any expression.
pub(crate) struct Row {
    pub array: SyntaxNode,
    /// Whether each value is something other than a literal null.
    keys: BTreeMap<String, bool>,
    upsert: bool,
}

/// A write call with at least one row written as an array.
pub(crate) struct Write {
    receiver: SyntaxNode,
    method: Method,
    pub rows: Vec<SyntaxNode>,
}

impl Write {
    pub fn at(call: &SyntaxNode) -> Option<Self> {
        let method = match php::call_method_name(call).as_str() {
            "create" => Method::Create,
            "upsert" => Method::Upsert,
            "update" => Method::Update,
            _ => return None,
        };
        let data = unwrap_php_parentheses(&local_call_argument(call, "data", 0)?);
        if data.kind() != PHP_ARRAY {
            return None;
        }
        let rows: Vec<_> = php::array_items(&data)
            .iter()
            // A key means that the outer list is missing or built elsewhere.
            .filter(|item| {
                php::array_item_key(item).is_none()
                    && item.child_token_of_kind(TK_ELLIPSIS).is_none()
            })
            .filter_map(php::array_item_value)
            .map(|value| unwrap_php_parentheses(&value))
            .filter(|row| row.kind() == PHP_ARRAY)
            .collect();
        (!rows.is_empty()).then_some(Self {
            receiver: php::call_receiver(call)?,
            method,
            rows,
        })
    }

    /// The row when its required fields can be checked: an `update()` never
    /// inserts, and an unknown key can supply any field.
    pub fn creation(&self, array: &SyntaxNode) -> Option<Row> {
        (self.method != Method::Update)
            .then(|| Row::new(array.clone(), self.method == Method::Upsert))?
    }
}

impl Row {
    fn new(array: SyntaxNode, upsert: bool) -> Option<Self> {
        let mut keys = BTreeMap::new();
        for item in php::array_items(&array) {
            // A spread or a computed key can supply any field.
            let key = php::array_item_key(&item).filter(|key| key.kind() == PHP_STRING)?;
            let name = php::string_value(&key);
            if name.contains(['$', '\\']) {
                return None;
            }
            let value = unwrap_php_parentheses(&php::array_item_value(&item)?);
            keys.insert(name, value.kind() != PHP_NULL);
        }
        Some(Self {
            array,
            keys,
            upsert,
        })
    }

    fn present(&self, name: &str) -> bool {
        self.keys.get(name) == Some(&true)
    }

    /// `create()` always inserts. An `upsert()` certainly does only when
    /// Shopware has to generate the ID. A correction of a misspelled key
    /// already tells how to supply that field.
    pub fn missing<'d>(
        &self,
        corrections: &[String],
        definition: &'d Definition,
        definitions: &'d [Definition],
    ) -> Vec<&'d str> {
        if self.upsert
            && definition
                .generated_create_key()
                .is_none_or(|key| self.present(key))
        {
            return Vec::new();
        }
        let child =
            definition.inheritance_aware && (self.present("parentId") || self.present("parent"));
        definition.missing_create_fields(
            child,
            |name| self.keys.contains_key(name) || corrections.iter().any(|field| field == name),
            |field| association_target(definitions, field),
        )
    }
}

impl PhpWriter {
    pub fn input_revision(&self) -> Option<u64> {
        Some(
            self.catalog
                .input_revision()?
                .wrapping_add(self.catalog.options.input_revision())
                .wrapping_add(self.repositories.input_revision()?),
        )
    }

    pub fn snapshot(&self, ctx: &Context) -> Option<Arc<Snapshot>> {
        self.catalog.snapshot(ctx)
    }

    /// The entity of the repository, only when it is certain.
    pub fn owner<'d>(
        &self,
        ctx: &Context,
        document: &TextDocument,
        names: &NameContext,
        write: &Write,
        definitions: &'d [Definition],
    ) -> Option<&'d Definition> {
        let state =
            swlsp_lsp_phpanalysis::for_document(&self.repositories.php, document).ok()??;
        self.repositories
            .resolve(ctx, &state, &write.receiver, definitions, names)
            .filter(|repository| repository.confirmed && !repository.sales_channel)
            .map(|repository| repository.definition)
    }
}
