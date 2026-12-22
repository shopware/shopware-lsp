//! PHPUnit test-double factory return types (`createMock` / `createStub`).

use std::borrow::Cow;

use swlsp_php_semantic::{Confidence, TypeFact, TypeSource};
use swlsp_php_types::{Kind, Type};
use swlsp_syntax::TextRange;

use super::{CallContext, Extension};
use crate::member_links::phpunit::{MOCK, STUB, TEST_CASE, has_unresolved_parent};

/// Preserves the mocked/stubbed target type alongside PHPUnit's
/// `MockObject`/`Stub` interface on `TestCase::createMock()` and
/// `TestCase::createStub()` calls, even when the installed PHPUnit stubs
/// only declare the native `MockObject`/`Stub` return type.
#[derive(Clone, Copy, Debug, Default)]
pub struct PhpUnitTypes;

impl Extension for PhpUnitTypes {
    fn infer_call(&self, context: &CallContext<'_>) -> Option<TypeFact> {
        let marker = if context.name.eq_ignore_ascii_case("createMock") {
            MOCK
        } else if context.name.eq_ignore_ascii_case("createStub") {
            STUB
        } else {
            return None;
        };
        if context.arguments.len() != 1 || context.receiver.kind() != Kind::Object {
            return None;
        }
        let first = &context.arguments[0];
        if first.ty.kind() != Kind::ClassString {
            return None;
        }
        let target = first.ty.argument(0);
        if target.kind() != Kind::Object || target.name().is_empty() {
            return None;
        }
        let snapshot = context.snapshot?;
        let receiver_name = context.receiver.name();
        if !snapshot.is_subtype_of(receiver_name, TEST_CASE) {
            if has_unresolved_parent(snapshot, receiver_name) {
                context.consults_index();
            }
            return None;
        }
        Some(TypeFact {
            ty: Type::intersection([target, Type::named(marker, Vec::new())]),
            confidence: Confidence::Declared,
            source: TypeSource::Framework,
            origin: TextRange::default(),
            reason: Cow::Borrowed("PHPUnit test double preserves the mocked class"),
        })
    }
}
