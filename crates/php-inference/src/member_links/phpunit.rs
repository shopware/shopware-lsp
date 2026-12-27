//! PHPUnit uses literal method names as references. Keep their ranges inside
//! the quotes so that normal member navigation and rename work unchanged.
use crate::DocumentTypeExt as _;
use rustc_hash::{FxHashMap, FxHashSet};
use swlsp_parser_php::query;
use swlsp_parser_php::syntax::{
    PHP_ATTRIBUTE_GROUP, PHP_MEMBER_ACCESS, PHP_MEMBER_CALL, PHP_NAME, PHP_SCOPED_ACCESS,
    PHP_STRING, TK_BLOCK_COMMENT,
};
use swlsp_php_resolver::MemberResolver;
use swlsp_php_semantic::{
    Document, NameKind, Reference, ReferenceOrigin, Snapshot, Str, SymbolKind,
};
use swlsp_php_types::{Kind, Type};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};
use swlsp_textutil::lowercase;

use super::{enclosing_class_view, name_context};
use crate::syntax::trimmed_start;

pub(crate) const TEST_CASE: &str = "PHPUnit\\Framework\\TestCase";
pub(crate) const MOCK: &str = "PHPUnit\\Framework\\MockObject\\MockObject";
pub(crate) const STUB: &str = "PHPUnit\\Framework\\MockObject\\Stub";

const DATA_PROVIDER_ATTR: &str = "PHPUnit\\Framework\\Attributes\\DataProvider";
const DATA_PROVIDER_EXTERNAL_ATTR: &str = "PHPUnit\\Framework\\Attributes\\DataProviderExternal";

#[derive(Clone)]
enum TestClassStatus {
    TestCase(Type),
    /// Not yet known to extend `TestCase`, but its `extends` chain contains a
    /// parent missing from the current snapshot (for example during a cold
    /// bulk index before the parent file is committed).
    Unresolved,
    /// Either has no parent class or its entire `extends` chain is resolved
    /// without reaching `TestCase`.
    Other,
}

/// Per-document cache so PHPUnit class-hierarchy checks run at most once per
/// class instead of once per method during `link_members_owned`.
#[derive(Default)]
pub(super) struct LinkState<'a> {
    classes: FxHashMap<&'a str, TestClassStatus>,
}

impl<'a> LinkState<'a> {
    fn class_status(
        &mut self,
        document: &Document,
        snapshot: &'a Snapshot,
        offset: u32,
    ) -> TestClassStatus {
        let Some(class) = enclosing_class_view(document, snapshot, offset) else {
            return TestClassStatus::Other;
        };
        if let Some(cached) = self.classes.get(class.id()) {
            return cached.clone();
        }
        let (_, extends, _) = class.hierarchy_names();
        let status = if extends.is_empty() {
            TestClassStatus::Other
        } else if snapshot.is_subtype_of(class.fully_qualified(), TEST_CASE) {
            TestClassStatus::TestCase(Type::named(class.fully_qualified(), Vec::new()))
        } else if has_unresolved_parent(snapshot, class.fully_qualified()) {
            TestClassStatus::Unresolved
        } else {
            TestClassStatus::Other
        };
        self.classes.insert(class.id(), status.clone());
        status
    }

    pub(super) fn expectation(
        &mut self,
        document: &Document,
        snapshot: &'a Snapshot,
        call: &SyntaxNode,
        receiver: &Type,
    ) -> Option<Reference> {
        let literal = query::argument_expression(call, 0)?;
        if literal.kind() != PHP_STRING {
            return None;
        }
        let Some(target) = mocked_type(receiver).or_else(|| {
            let expects = query::call_receiver(call)?;
            if expects.kind() != PHP_MEMBER_CALL
                || !query::call_method_name(&expects).eq_ignore_ascii_case("expects")
            {
                return None;
            }
            mocked_type(&document.type_of(&query::call_receiver(&expects)?).ty)
        }) else {
            // Only request settling when the receiver is already a PHPUnit type
            // or the call lives inside a PHPUnit/unresolved test class — avoid
            // re-indexing unrelated files calling `$x->method('...')`.
            let phpunit_receiver = is_phpunit_prefix(receiver.name());
            let maybe_test = receiver.is_unknown()
                && !matches!(
                    self.class_status(document, snapshot, trimmed_start(call)),
                    TestClassStatus::Other
                );
            if phpunit_receiver || maybe_test {
                crate::extensions::require_settle();
            }
            return None;
        };
        literal_reference(
            document,
            snapshot,
            target,
            &literal,
            ReferenceOrigin::MockExpectation,
        )
    }

    pub(super) fn providers(
        &mut self,
        document: &Document,
        snapshot: &'a Snapshot,
        method: &SyntaxNode,
        references: &mut Vec<Reference>,
    ) {
        let status = self.class_status(document, snapshot, trimmed_start(method));
        if matches!(status, TestClassStatus::Other) {
            return;
        }
        let target_opt = match &status {
            TestClassStatus::TestCase(target) => Some(target),
            TestClassStatus::Unresolved => None,
            TestClassStatus::Other => return,
        };
        if method
            .children()
            .any(|child| child.kind() == PHP_ATTRIBUTE_GROUP)
        {
            let mut cached_context = None;
            for attr in query::attributes(method) {
                let context = cached_context
                    .get_or_insert_with(|| name_context(document, trimmed_start(&attr)));
                let name = context.resolve_class(&query::attribute_name(&attr));
                let external = name.eq_ignore_ascii_case(DATA_PROVIDER_EXTERNAL_ATTR);
                if !external && !name.eq_ignore_ascii_case(DATA_PROVIDER_ATTR) {
                    continue;
                }
                let Some(owner_target) = target_opt else {
                    crate::extensions::require_settle();
                    return;
                };
                let mut target = owner_target.clone();
                let argument = |key: &str, position: usize| {
                    let index = query::arguments(&attr)
                        .enumerate()
                        .find(|(i, arg)| {
                            let label = query::argument_name(arg);
                            label == key || (label.is_empty() && *i == position)
                        })?
                        .0;
                    query::argument_expression(&attr, index)
                };
                if external {
                    let Some(class) = argument("className", 0) else {
                        continue;
                    };
                    if !matches!(class.kind(), PHP_MEMBER_ACCESS | PHP_SCOPED_ACCESS)
                        || !class
                            .children()
                            .next()
                            .is_some_and(|c| c.kind() == PHP_NAME)
                    {
                        continue;
                    }
                    let class = query::scoped_access_class(&class, "class");
                    if class.is_empty() || class.eq_ignore_ascii_case("parent") {
                        continue;
                    }
                    if !class.eq_ignore_ascii_case("self") && !class.eq_ignore_ascii_case("static")
                    {
                        target = Type::named(&context.resolve_class(&class), Vec::new());
                    }
                }
                if let Some(literal) = argument("methodName", usize::from(external))
                    && let Some(reference) = literal_reference(
                        document,
                        snapshot,
                        target,
                        &literal,
                        ReferenceOrigin::DataProvider,
                    )
                {
                    references.push(reference);
                }
            }
        }
        annotations(document, snapshot, method, references, target_opt);
    }
}

/// Whether walking `class_name`'s `extends` chain reaches any class name that
/// has no declaration in `snapshot` yet (resident summary lookup only).
pub(crate) fn has_unresolved_parent(snapshot: &Snapshot, class_name: &str) -> bool {
    if class_name.is_empty() {
        return false;
    }
    let mut pending = vec![Str::from(class_name)];
    let mut visited = FxHashSet::default();
    while let Some(name) = pending.pop() {
        if !visited.insert(lowercase(&name)) {
            continue;
        }
        let mut found = false;
        snapshot.visit_class_views(&name, |view| {
            found = true;
            let (_, extends, _) = view.hierarchy_names();
            for parent in extends {
                if !parent.is_empty() {
                    pending.push(parent.clone());
                }
            }
            true
        });
        if !found {
            return true;
        }
    }
    false
}

fn is_phpunit_prefix(name: &str) -> bool {
    const PREFIX: &str = "PHPUnit\\";
    let trimmed = name.trim_start_matches('\\');
    trimmed.len() >= PREFIX.len()
        && trimmed.is_char_boundary(PREFIX.len())
        && trimmed[..PREFIX.len()].eq_ignore_ascii_case(PREFIX)
}

fn mocked_type(receiver: &Type) -> Option<Type> {
    if receiver.kind() != Kind::Intersection {
        return None;
    }
    let [a, b] = receiver.arguments() else {
        return None;
    };
    let marker =
        |ty: &Type| ty.name().eq_ignore_ascii_case(MOCK) || ty.name().eq_ignore_ascii_case(STUB);
    let target = match (marker(a), marker(b)) {
        (true, false) => b,
        (false, true) => a,
        _ => return None,
    };
    (target.kind() == Kind::Object && !target.name().is_empty()).then(|| target.clone())
}

fn literal_reference(
    document: &Document,
    snapshot: &Snapshot,
    receiver: Type,
    literal: &SyntaxNode,
    origin: ReferenceOrigin,
) -> Option<Reference> {
    if literal.kind() != PHP_STRING {
        return None;
    }
    let range = query::string_content_range(literal);
    if range == literal.range_trimmed_trivia() {
        return None;
    }
    let name = query::string_value(literal);
    method_reference(document, snapshot, receiver, &name, range, origin)
}

fn method_reference(
    document: &Document,
    snapshot: &Snapshot,
    receiver: Type,
    name: &str,
    range: TextRange,
    origin: ReferenceOrigin,
) -> Option<Reference> {
    if !is_valid_method_name(name) {
        return None;
    }
    let mut reference = Reference {
        kind: NameKind::Member,
        target_kind: SymbolKind::Method,
        scope: document.scope_at(range.start().into()).map_or(0, |s| s.id),
        origin,
        name: name.into(),
        range,
        ..Reference::default()
    };
    if !name.is_empty() {
        MemberResolver::new(snapshot).visit_method_ids(&receiver, name, |candidate| {
            reference.add_candidate(candidate.symbol_id());
            true
        });
    }
    reference.receiver = receiver;
    Some(reference)
}

fn is_valid_method_name(name: &str) -> bool {
    name.bytes().enumerate().all(|(i, b)| {
        b == b'_' || b >= 128 || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit())
    })
}

fn annotations(
    document: &Document,
    snapshot: &Snapshot,
    method: &SyntaxNode,
    references: &mut Vec<Reference>,
    target: Option<&Type>,
) {
    for child in method
        .children_with_tokens()
        .take_while(|c| c.as_node().is_none())
    {
        let Some(token) = child
            .as_token()
            .filter(|t| t.kind() == TK_BLOCK_COMMENT && t.text().starts_with("/**"))
        else {
            continue;
        };
        for (offset, _) in token.text().match_indices("@dataProvider") {
            let before = &token.text()[..offset];
            if !before
                .rsplit_once('\n')
                .map_or(before, |(_, s)| s)
                .trim_matches([' ', '\t', '/', '*'])
                .is_empty()
            {
                continue;
            }
            let rest = &token.text()[offset + "@dataProvider".len()..];
            if !rest.starts_with([' ', '\t']) {
                continue;
            }
            let rest = rest.trim_start_matches([' ', '\t']);
            let Some(raw) = rest.split_whitespace().next() else {
                continue;
            };
            let name = raw.strip_suffix("*/").unwrap_or(raw);
            if name.is_empty() || !is_valid_method_name(name) {
                continue;
            }
            let Some(target) = target else {
                crate::extensions::require_settle();
                return;
            };
            let start = token.text_range().start()
                + TextSize::from((token.text().len() - rest.len()) as u32);
            if let Some(reference) = method_reference(
                document,
                snapshot,
                target.clone(),
                name,
                TextRange::at(start, TextSize::of(name)),
                ReferenceOrigin::DataProviderAnnotation,
            ) {
                references.push(reference);
            }
        }
    }
}
