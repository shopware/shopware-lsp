//! The class constants a call can return.

use std::collections::HashMap;
use std::rc::Rc;

use swlsp_ide_php_support::diagnostics::common::call_target_name;
use swlsp_lsp_phpanalysis::State;
use swlsp_php_resolver::MemberResolver;
use swlsp_php_semantic::{
    CallValue, CallValueKind, Flags, Reference, Snapshot, SymbolKind, SymbolView, Visibility,
};
use swlsp_php_types::Type;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};
use swlsp_textutil::eq_ignore_case;

/// Methods whose declaration does not name their constants: the declaring
/// class, the method, and the constants as class and name pattern.
const KNOWN: &[(&str, &str, &str, &str)] = &[
    (RESPONSE, "getStatusCode", RESPONSE, "HTTP_*"),
    (
        "Symfony\\Component\\HttpKernel\\Exception\\HttpExceptionInterface",
        "getStatusCode",
        RESPONSE,
        "HTTP_*",
    ),
    (
        "Symfony\\Contracts\\HttpClient\\ResponseInterface",
        "getStatusCode",
        RESPONSE,
        "HTTP_*",
    ),
    (
        "Symfony\\Component\\BrowserKit\\Response",
        "getStatusCode",
        RESPONSE,
        "HTTP_*",
    ),
    (
        "Psr\\Http\\Message\\ResponseInterface",
        "getStatusCode",
        RESPONSE,
        "HTTP_*",
    ),
    (REQUEST, "getMethod", REQUEST, "METHOD_*"),
    (REQUEST, "getRealMethod", REQUEST, "METHOD_*"),
    (
        "Psr\\Http\\Message\\RequestInterface",
        "getMethod",
        REQUEST,
        "METHOD_*",
    ),
];
const RESPONSE: &str = "Symfony\\Component\\HttpFoundation\\Response";
const REQUEST: &str = "Symfony\\Component\\HttpFoundation\\Request";

/// A constant and the class that references should name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ConstantRef {
    pub class: String,
    pub name: String,
}

struct Candidate {
    constant: ConstantRef,
    value: Type,
    public: bool,
}

/// The constants one method or function can return.
#[derive(Default)]
struct Returned {
    /// Named by the declaration, a metadata file or [`KNOWN`].
    declared: Vec<Candidate>,
    /// Seen in return statements.
    body: Vec<Candidate>,
}

pub(super) struct Constants<'a> {
    snapshot: &'a Snapshot,
    references: HashMap<u32, &'a Reference>,
    returned: HashMap<String, Rc<Returned>>,
}

impl<'a> Constants<'a> {
    pub fn new(state: &'a State) -> Self {
        Self {
            snapshot: &state.snapshot,
            references: state
                .document
                .references
                .iter()
                .map(|reference| (u32::from(reference.range.start()), reference))
                .collect(),
            returned: HashMap::new(),
        }
    }

    /// The one constant with `value` that every target of `call` can return.
    /// `declared_only` ignores what return statements show.
    pub fn matching(
        &mut self,
        call: &SyntaxNode,
        value: &Type,
        declared_only: bool,
        enclosing: Option<&str>,
    ) -> Option<ConstantRef> {
        let name = call_target_name(call)?;
        let start = u32::from(name.range_trimmed_trivia().start());
        let reference = *self.references.get(&start)?;
        let targets: Vec<_> = if reference.resolved.is_empty() {
            reference.candidate_ids().to_vec()
        } else {
            vec![reference.resolved.clone()]
        };
        let mut result: Option<ConstantRef> = None;
        for id in &targets {
            let returned = self.returned(id)?;
            let usable = |candidates: &[Candidate]| {
                unique(candidates.iter().filter(|candidate| {
                    candidate.value == *value
                        && (candidate.public
                            || enclosing == Some(candidate.constant.class.as_str()))
                }))
            };
            let found = usable(&returned.declared)
                .or_else(|| (!declared_only).then(|| usable(&returned.body)).flatten())?;
            if result.as_ref().is_some_and(|result| *result != found) {
                return None;
            }
            result = Some(found);
        }
        result
    }

    fn returned(&mut self, id: &str) -> Option<Rc<Returned>> {
        if let Some(known) = self.returned.get(id) {
            return Some(known.clone());
        }
        let target = self.snapshot.symbol_view(id)?;
        let returned = Rc::new(match target.kind() {
            SymbolKind::Method => self.method_constants(target),
            SymbolKind::Function => self.function_constants(target),
            _ => return None,
        });
        self.returned.insert(id.to_owned(), returned.clone());
        Some(returned)
    }

    fn function_constants(&self, function: SymbolView<'a>) -> Returned {
        let mut result = self.symbol_constants(function);
        self.snapshot
            .visit_function_call_contracts(function.fully_qualified(), |contract| {
                self.add_expected(&contract.expected_return_values, &mut result.declared);
                true
            });
        result
    }

    fn method_constants(&self, method: SymbolView<'a>) -> Returned {
        let Some(class) = self.snapshot.symbol_view(method.container()) else {
            return Returned::default();
        };
        let mut result = self.symbol_constants(method);
        let receiver = Type::named(class.fully_qualified(), Vec::new());
        self.snapshot
            .visit_method_call_contracts(&receiver, method.name(), |contract| {
                self.add_expected(&contract.expected_return_values, &mut result.declared);
                true
            });
        for (owner, name, constant_class, pattern) in KNOWN {
            if eq_ignore_case(method.name(), name)
                && self.snapshot.is_subtype_of(class.fully_qualified(), owner)
            {
                self.add(constant_class, pattern, &mut result.declared);
            }
        }
        if result.declared.is_empty() {
            // An override without its own PHPDoc inherits the contract.
            for parent in
                MemberResolver::new(self.snapshot).method_declarations(class, method.name())
            {
                result.declared = self.symbol_constants(parent).declared;
                if !result.declared.is_empty() {
                    break;
                }
            }
        }
        result
    }

    /// What the declaration itself says about its constants.
    fn symbol_constants(&self, view: SymbolView<'a>) -> Returned {
        let symbol = view.materialize_stored();
        let class = self
            .snapshot
            .symbol_view(&symbol.container)
            .map(|class| class.fully_qualified())
            .unwrap_or_default();
        let mut result = Returned::default();
        for constant in symbol.documented_constants() {
            if let Some(receiver) = self.receiver(&constant.receiver, class) {
                self.add(receiver, &constant.name, &mut result.declared);
            }
        }
        for constant in symbol.constant_returns() {
            if let Some(receiver) = self.receiver(&constant.receiver, class) {
                self.add(receiver, &constant.name, &mut result.body);
            }
        }
        result
    }

    fn receiver<'b>(&self, receiver: &'b str, class: &'b str) -> Option<&'b str>
    where
        'a: 'b,
    {
        match receiver {
            "self" | "static" => Some(class),
            "parent" => {
                let view = self.snapshot.class_views(class).into_iter().next()?;
                let (_, extends, _) = view.hierarchy_names();
                extends.first().map(|name| name.as_str())
            }
            _ => Some(receiver),
        }
    }

    fn add_expected(&self, values: &[CallValue], result: &mut Vec<Candidate>) {
        for value in values {
            if value.kind == CallValueKind::ClassConstant
                && let Some((class, name)) = value.value.split_once("::")
            {
                self.add(class.trim(), name.trim(), result);
            }
        }
    }

    /// Adds the constants of `class` that `pattern` names.
    fn add(&self, class: &str, pattern: &str, result: &mut Vec<Candidate>) {
        let Some(declaration) = self.snapshot.class_views(class).into_iter().next() else {
            return;
        };
        // A trait's constants can't be read through the trait.
        if declaration.kind() == SymbolKind::Trait {
            return;
        }
        let class = declaration.fully_qualified();
        let (name, wildcard) = match pattern.split_once('*') {
            Some(parts) => ("", Some(parts)),
            None => (pattern, None),
        };
        let receiver = Type::named(class, Vec::new());
        MemberResolver::new(self.snapshot).visit_constant_ids(&receiver, name, |constant| {
            let matches = wildcard.is_none_or(|(prefix, suffix)| {
                constant.name().len() >= prefix.len() + suffix.len()
                    && constant.name().starts_with(prefix)
                    && constant.name().ends_with(suffix)
            });
            if matches
                && constant.kind() == SymbolKind::ClassConstant
                && !constant.flags().has(Flags::DEPRECATED)
            {
                result.push(Candidate {
                    constant: ConstantRef {
                        class: class.to_owned(),
                        name: constant.name().to_owned(),
                    },
                    value: constant.materialize_stored().ty,
                    public: constant.visibility() == Visibility::Public,
                });
            }
            true
        });
    }
}

/// The only constant among `candidates`; several with one value are ambiguous.
fn unique<'c>(mut candidates: impl Iterator<Item = &'c Candidate>) -> Option<ConstantRef> {
    let first = &candidates.next()?.constant;
    candidates
        .all(|candidate| candidate.constant == *first)
        .then(|| first.clone())
}
