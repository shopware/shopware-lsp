//! Declarative PHP quick fixes backed by [`swlsp_php_rewrite::Editor`].
//!
//! Analyzers construct a [`PhpEditPlan`] from typed operations (range
//! replacements, class-reference imports, class hierarchy/member edits,
//! argument/parameter edits, native type edits) and attach it directly to a
//! [`Problem`]. One shared [`PhpEditFix`] executes the operations against the
//! live CST and optionally removes orphaned `use` imports.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use swlsp_ide::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer};
use swlsp_ide::inspections::{BoundInspection, suggestion_bound_fixes};
use swlsp_lsp::{
    BoundFix, BoxError, Context, FixContext, FixId, FixPresentation, FixResolution, Inspection,
    InspectionDefinition, Problem, QuickFix, RewriteQuickFix, bind_fix,
};
use swlsp_php_rewrite::Editor;
use swlsp_rewrite::{HandleError, WorkspacePlan};
use swlsp_syntax::{SyntaxElement, SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

use crate::inspections::ClassConstantFix;

/// Stable fix ID for declarative PHP editor rewrites ([`PhpEditFix`]).
pub const PHP_EDIT_FIX_ID: &str = "apply-php-edits";

fn is_false(value: &bool) -> bool {
    !*value
}

/// Extension methods on [`FixContext`] for custom PHP rewrite fixes.
pub trait FixContextPhpExt {
    /// Resolves the PHP root node and creates an [`Editor`] for the fix document.
    fn php_editor(&self) -> Result<(Editor<'_>, SyntaxNode), BoxError>;

    /// Compiles `editor`'s edits into a versioned single-document plan,
    /// optionally removing imports orphaned by the edit.
    fn finish_php_editor(
        &self,
        editor: &Editor<'_>,
        clean_imports: bool,
    ) -> Result<WorkspacePlan, BoxError>;
}

impl FixContextPhpExt for FixContext {
    fn php_editor(&self) -> Result<(Editor<'_>, SyntaxNode), BoxError> {
        let root = self.document.root().ok_or(HandleError::Missing)?;
        let editor = Editor::new(self.source(), Some(&root));
        Ok((editor, root))
    }

    fn finish_php_editor(
        &self,
        editor: &Editor<'_>,
        clean_imports: bool,
    ) -> Result<WorkspacePlan, BoxError> {
        let mut edits = editor.finish()?;
        if clean_imports {
            edits = swlsp_php_imports::remove_orphaned_imports(self.source(), edits)?;
        }
        Ok(self.single_document_plan(edits))
    }
}

/// Identifies a specific CST node in the document by exact range and raw kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeRef {
    pub start: u32,
    pub end: u32,
    pub kind: u16,
}

impl NodeRef {
    pub fn of(node: &SyntaxNode) -> Self {
        let range = node.text_range();
        Self {
            start: u32::from(range.start()),
            end: u32::from(range.end()),
            kind: node.kind().0,
        }
    }

    pub fn resolve(self, root: &SyntaxNode) -> Result<SyntaxNode, BoxError> {
        let range = TextRange::new(TextSize::from(self.start), TextSize::from(self.end));
        if range.end() > root.text_range().end() {
            return Err(Box::new(HandleError::Stale));
        }
        let mut candidate = match root.covering_element(range) {
            SyntaxElement::Node(node) => Some(node),
            SyntaxElement::Token(token) => token.parent(),
        };
        while let Some(node) = candidate {
            if node.kind().0 == self.kind && node.text_range() == range {
                return Ok(node);
            }
            if node.text_range().len() > range.len() {
                break;
            }
            candidate = node.parent();
        }
        Err(Box::new(HandleError::Stale))
    }
}

/// A PHP source fragment whose `imports` map placeholders in `text` to fully
/// qualified class names resolved through [`Editor::class_reference`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PhpSnippet {
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub imports: Vec<(String, String)>,
}

impl PhpSnippet {
    /// Literal PHP text without class imports.
    pub fn raw(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            imports: Vec::new(),
        }
    }

    /// Reference to `fqcn`, adding a `use` import when unambiguous.
    pub fn class_ref(fqcn: impl Into<String>) -> Self {
        Self::raw("{0}").with_import("{0}", fqcn)
    }

    /// `Class::CONSTANT` (or `Class::class`), adding a `use` import for `fqcn`.
    pub fn class_const(fqcn: impl Into<String>, constant: &str) -> Self {
        Self::raw(format!("{{0}}::{constant}")).with_import("{0}", fqcn)
    }

    /// Native PHP type expression (including `?`, `|`, `&`, `(...)`), importing
    /// every namespaced class name it mentions.
    pub fn type_expr(type_text: &str) -> Self {
        let mut text = String::with_capacity(type_text.len());
        let mut imports = Vec::new();
        let mut token_start: Option<usize> = None;
        let push_segment =
            |segment: &str, text: &mut String, imports: &mut Vec<(String, String)>| {
                let trimmed = segment.trim();
                if trimmed.contains('\\') {
                    let placeholder = format!("{{{}}}", imports.len());
                    text.push_str(&placeholder);
                    imports.push((placeholder, trimmed.trim_matches('\\').to_owned()));
                } else {
                    text.push_str(segment);
                }
            };
        for (index, ch) in type_text.char_indices() {
            if matches!(ch, '?' | '|' | '&' | '(' | ')' | ' ' | '\t') {
                if let Some(start) = token_start.take() {
                    push_segment(&type_text[start..index], &mut text, &mut imports);
                }
                text.push(ch);
            } else if token_start.is_none() {
                token_start = Some(index);
            }
        }
        if let Some(start) = token_start {
            push_segment(&type_text[start..], &mut text, &mut imports);
        }
        Self { text, imports }
    }

    /// Replaces `placeholder` in `self.text` with [`Editor::class_reference`]
    /// for `fqcn`.
    pub fn with_import(mut self, placeholder: impl Into<String>, fqcn: impl Into<String>) -> Self {
        self.imports.push((
            placeholder.into(),
            fqcn.into().trim_matches('\\').to_owned(),
        ));
        self
    }

    fn render(&self, editor: &mut Editor<'_>) -> Result<String, BoxError> {
        let mut rendered = self.text.clone();
        for (placeholder, fqcn) in &self.imports {
            let reference = editor.class_reference(fqcn)?;
            rendered = rendered.replace(placeholder, &reference);
        }
        Ok(rendered)
    }
}

/// One structural or range edit executed against a PHP [`Editor`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum PhpEditOp {
    ReplaceRange {
        start: u32,
        end: u32,
        expected: String,
        snippet: PhpSnippet,
        #[serde(default, skip_serializing_if = "is_false")]
        remove_line: bool,
    },
    Insert {
        offset: u32,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        expected_before: String,
        snippet: PhpSnippet,
    },
    SetExtends {
        node: NodeRef,
        parent: PhpSnippet,
    },
    RemoveExtends {
        node: NodeRef,
    },
    AddImplements {
        node: NodeRef,
        interface: PhpSnippet,
    },
    RemoveImplements {
        node: NodeRef,
        interface: String,
    },
    AddAttribute {
        node: NodeRef,
        attribute: PhpSnippet,
    },
    InsertClassMember {
        node: NodeRef,
        declaration: PhpSnippet,
    },
    RemoveClassMember {
        node: NodeRef,
    },
    InsertArgument {
        node: NodeRef,
        index: usize,
        value: PhpSnippet,
    },
    AppendArgument {
        node: NodeRef,
        value: PhpSnippet,
    },
    RemoveArgument {
        node: NodeRef,
        index: usize,
    },
    InsertParameter {
        node: NodeRef,
        index: usize,
        declaration: PhpSnippet,
    },
    AppendParameter {
        node: NodeRef,
        declaration: PhpSnippet,
    },
    RemoveParameter {
        node: NodeRef,
        index: usize,
    },
    SetParameterType {
        node: NodeRef,
        type_expr: PhpSnippet,
    },
    SetPropertyType {
        node: NodeRef,
        type_expr: PhpSnippet,
    },
    SetReturnType {
        node: NodeRef,
        type_expr: PhpSnippet,
    },
}

/// Serializable payload for [`PhpEditFix`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PhpEditPayload {
    pub title: String,
    pub ops: Vec<PhpEditOp>,
    #[serde(skip_serializing_if = "is_false")]
    pub preferred: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub lazy: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub clean_imports: bool,
}

/// Builder for a declarative PHP quick fix bound directly on a [`Problem`].
#[derive(Debug, Clone)]
pub struct PhpEditPlan {
    payload: PhpEditPayload,
}

impl PhpEditPlan {
    /// Starts a preferred, eager PHP rewrite plan with `title`.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            payload: PhpEditPayload {
                title: title.into(),
                ops: Vec::new(),
                preferred: true,
                lazy: false,
                clean_imports: false,
            },
        }
    }

    pub fn op(mut self, op: PhpEditOp) -> Self {
        self.payload.ops.push(op);
        self
    }

    pub fn replace_range(
        self,
        range: TextRange,
        expected: impl Into<String>,
        snippet: PhpSnippet,
    ) -> Self {
        self.op(PhpEditOp::ReplaceRange {
            start: u32::from(range.start()),
            end: u32::from(range.end()),
            expected: expected.into(),
            snippet,
            remove_line: false,
        })
    }

    pub fn replace_node(self, node: &SyntaxNode, snippet: PhpSnippet) -> Self {
        self.replace_range(
            node.range_trimmed_trivia(),
            node.text().to_string().trim(),
            snippet,
        )
    }

    pub fn insert(self, offset: u32, snippet: PhpSnippet) -> Self {
        self.op(PhpEditOp::Insert {
            offset,
            expected_before: String::new(),
            snippet,
        })
    }

    pub fn insert_after(
        self,
        offset: u32,
        expected_before: impl Into<String>,
        snippet: PhpSnippet,
    ) -> Self {
        self.op(PhpEditOp::Insert {
            offset,
            expected_before: expected_before.into(),
            snippet,
        })
    }

    pub fn set_extends(self, class: &SyntaxNode, parent: PhpSnippet) -> Self {
        self.op(PhpEditOp::SetExtends {
            node: NodeRef::of(class),
            parent,
        })
    }

    pub fn remove_extends(self, class: &SyntaxNode) -> Self {
        self.op(PhpEditOp::RemoveExtends {
            node: NodeRef::of(class),
        })
    }

    pub fn add_implements(self, class: &SyntaxNode, interface: PhpSnippet) -> Self {
        self.op(PhpEditOp::AddImplements {
            node: NodeRef::of(class),
            interface,
        })
    }

    pub fn remove_implements(self, class: &SyntaxNode, interface: impl Into<String>) -> Self {
        self.op(PhpEditOp::RemoveImplements {
            node: NodeRef::of(class),
            interface: interface.into(),
        })
    }

    pub fn add_attribute(self, owner: &SyntaxNode, attribute: PhpSnippet) -> Self {
        self.op(PhpEditOp::AddAttribute {
            node: NodeRef::of(owner),
            attribute,
        })
    }

    pub fn insert_class_member(self, class: &SyntaxNode, declaration: PhpSnippet) -> Self {
        self.op(PhpEditOp::InsertClassMember {
            node: NodeRef::of(class),
            declaration,
        })
    }

    pub fn remove_class_member(self, member: &SyntaxNode) -> Self {
        self.op(PhpEditOp::RemoveClassMember {
            node: NodeRef::of(member),
        })
    }

    pub fn insert_argument(self, call: &SyntaxNode, index: usize, value: PhpSnippet) -> Self {
        self.op(PhpEditOp::InsertArgument {
            node: NodeRef::of(call),
            index,
            value,
        })
    }

    pub fn append_argument(self, call: &SyntaxNode, value: PhpSnippet) -> Self {
        self.op(PhpEditOp::AppendArgument {
            node: NodeRef::of(call),
            value,
        })
    }

    pub fn remove_argument(self, call: &SyntaxNode, index: usize) -> Self {
        self.op(PhpEditOp::RemoveArgument {
            node: NodeRef::of(call),
            index,
        })
    }

    pub fn insert_parameter(
        self,
        function_like: &SyntaxNode,
        index: usize,
        declaration: PhpSnippet,
    ) -> Self {
        self.op(PhpEditOp::InsertParameter {
            node: NodeRef::of(function_like),
            index,
            declaration,
        })
    }

    pub fn append_parameter(self, function_like: &SyntaxNode, declaration: PhpSnippet) -> Self {
        self.op(PhpEditOp::AppendParameter {
            node: NodeRef::of(function_like),
            declaration,
        })
    }

    pub fn remove_parameter(self, function_like: &SyntaxNode, index: usize) -> Self {
        self.op(PhpEditOp::RemoveParameter {
            node: NodeRef::of(function_like),
            index,
        })
    }

    pub fn set_parameter_type(self, parameter: &SyntaxNode, type_expr: PhpSnippet) -> Self {
        self.op(PhpEditOp::SetParameterType {
            node: NodeRef::of(parameter),
            type_expr,
        })
    }

    pub fn set_property_type(self, property: &SyntaxNode, type_expr: PhpSnippet) -> Self {
        self.op(PhpEditOp::SetPropertyType {
            node: NodeRef::of(property),
            type_expr,
        })
    }

    pub fn set_return_type(self, function_like: &SyntaxNode, type_expr: PhpSnippet) -> Self {
        self.op(PhpEditOp::SetReturnType {
            node: NodeRef::of(function_like),
            type_expr,
        })
    }

    pub fn preferred(mut self, preferred: bool) -> Self {
        self.payload.preferred = preferred;
        self
    }

    pub fn not_preferred(self) -> Self {
        self.preferred(false)
    }

    pub fn lazy(mut self) -> Self {
        self.payload.lazy = true;
        self
    }

    /// Removes any `use` imports orphaned by this rewrite.
    pub fn clean_imports(mut self) -> Self {
        self.payload.clean_imports = true;
        self
    }

    pub fn into_fix(self) -> BoundFix {
        bind_fix(PHP_EDIT_FIX_ID, self.payload)
    }
}

/// Extension methods for attaching [`PhpEditPlan`] fixes directly on [`Problem`].
pub trait ProblemPhpEditExt: Sized {
    fn with_php_edit(self, plan: PhpEditPlan) -> Self;
}

impl ProblemPhpEditExt for Problem {
    fn with_php_edit(mut self, plan: PhpEditPlan) -> Self {
        self.fixes.push(plan.into_fix());
        self
    }
}

/// Executes declarative [`PhpEditOp`] plans against [`Editor`].
#[derive(Debug, Clone, Copy, Default)]
pub struct PhpEditFix;

impl QuickFix for PhpEditFix {
    fn id(&self) -> FixId {
        FixId::from(PHP_EDIT_FIX_ID)
    }

    fn present(
        &self,
        _ctx: &Context,
        fix: &FixContext,
    ) -> Result<Option<FixPresentation>, BoxError> {
        let payload: PhpEditPayload = fix.fix_payload()?;
        if payload.title.is_empty() || payload.ops.is_empty() {
            return Ok(None);
        }
        let resolution = if payload.lazy {
            FixResolution::Lazy
        } else {
            FixResolution::Eager
        };
        Ok(Some(
            FixPresentation::quick_fix(payload.title)
                .preferred(payload.preferred)
                .resolution(resolution),
        ))
    }

    fn as_rewrite(&self) -> Option<&dyn RewriteQuickFix> {
        Some(self)
    }
}

impl RewriteQuickFix for PhpEditFix {
    fn build(&self, _ctx: &Context, fix: &FixContext) -> Result<WorkspacePlan, BoxError> {
        let payload: PhpEditPayload = fix.fix_payload()?;
        if payload.ops.is_empty() {
            return Err(Box::new(HandleError::Stale));
        }
        fix.resolve_anchor()?;
        let (mut editor, root) = fix.php_editor()?;
        let source = fix.source();
        for op in &payload.ops {
            apply_op(source, &root, &mut editor, op)?;
        }
        fix.finish_php_editor(&editor, payload.clean_imports)
    }
}

fn apply_op(
    source: &str,
    root: &SyntaxNode,
    editor: &mut Editor<'_>,
    op: &PhpEditOp,
) -> Result<(), BoxError> {
    match op {
        PhpEditOp::ReplaceRange {
            start,
            end,
            expected,
            snippet,
            remove_line,
        } => {
            let (s, e) = (*start as usize, *end as usize);
            if s > e || e > source.len() {
                return Err(Box::new(HandleError::Stale));
            }
            if s < e && (expected.is_empty() || source.get(s..e) != Some(expected.as_str())) {
                return Err(Box::new(HandleError::Stale));
            }
            let replacement = snippet.render(editor)?;
            let range = if *remove_line && replacement.is_empty() {
                whole_line(source, s, e)
            } else {
                TextRange::new(TextSize::from(*start), TextSize::from(*end))
            };
            editor.replace_range(range, replacement)?;
        }
        PhpEditOp::Insert {
            offset,
            expected_before,
            snippet,
        } => {
            let pos = *offset as usize;
            if pos > source.len() {
                return Err(Box::new(HandleError::Stale));
            }
            if !expected_before.is_empty()
                && !source
                    .get(..pos)
                    .is_some_and(|before| before.ends_with(expected_before.as_str()))
            {
                return Err(Box::new(HandleError::Stale));
            }
            let rendered = snippet.render(editor)?;
            editor.insert(*offset, rendered)?;
        }
        PhpEditOp::SetExtends { node, parent } => {
            let class = node.resolve(root)?;
            let rendered = parent.render(editor)?;
            editor.set_extends(&class, &rendered)?;
        }
        PhpEditOp::RemoveExtends { node } => {
            let class = node.resolve(root)?;
            if !editor.remove_extends(&class)? {
                return Err(Box::new(HandleError::Stale));
            }
        }
        PhpEditOp::AddImplements { node, interface } => {
            let class = node.resolve(root)?;
            let rendered = interface.render(editor)?;
            editor.add_implements(&class, &rendered)?;
        }
        PhpEditOp::RemoveImplements { node, interface } => {
            let class = node.resolve(root)?;
            if !editor.remove_implements(&class, interface)? {
                return Err(Box::new(HandleError::Stale));
            }
        }
        PhpEditOp::AddAttribute { node, attribute } => {
            let owner = node.resolve(root)?;
            let rendered = attribute.render(editor)?;
            editor.add_attribute(&owner, &rendered)?;
        }
        PhpEditOp::InsertClassMember { node, declaration } => {
            let class = node.resolve(root)?;
            let rendered = declaration.render(editor)?;
            editor.insert_class_member(&class, &rendered)?;
        }
        PhpEditOp::RemoveClassMember { node } => {
            let member = node.resolve(root)?;
            editor.remove_class_member(&member)?;
        }
        PhpEditOp::InsertArgument { node, index, value } => {
            let call = node.resolve(root)?;
            let rendered = value.render(editor)?;
            editor.insert_argument(&call, *index, &rendered)?;
        }
        PhpEditOp::AppendArgument { node, value } => {
            let call = node.resolve(root)?;
            let rendered = value.render(editor)?;
            editor.append_argument(&call, &rendered)?;
        }
        PhpEditOp::RemoveArgument { node, index } => {
            let call = node.resolve(root)?;
            editor.remove_argument(&call, *index)?;
        }
        PhpEditOp::InsertParameter {
            node,
            index,
            declaration,
        } => {
            let function_like = node.resolve(root)?;
            let rendered = declaration.render(editor)?;
            editor.insert_parameter(&function_like, *index, &rendered)?;
        }
        PhpEditOp::AppendParameter { node, declaration } => {
            let function_like = node.resolve(root)?;
            let rendered = declaration.render(editor)?;
            editor.append_parameter(&function_like, &rendered)?;
        }
        PhpEditOp::RemoveParameter { node, index } => {
            let function_like = node.resolve(root)?;
            editor.remove_parameter(&function_like, *index)?;
        }
        PhpEditOp::SetParameterType { node, type_expr } => {
            let parameter = node.resolve(root)?;
            let rendered = type_expr.render(editor)?;
            editor.set_parameter_type(&parameter, &rendered)?;
        }
        PhpEditOp::SetPropertyType { node, type_expr } => {
            let property = node.resolve(root)?;
            let rendered = type_expr.render(editor)?;
            editor.set_property_type(&property, &rendered)?;
        }
        PhpEditOp::SetReturnType { node, type_expr } => {
            let function_like = node.resolve(root)?;
            let rendered = type_expr.render(editor)?;
            editor.set_return_type(&function_like, &rendered)?;
        }
    }
    Ok(())
}

fn whole_line(source: &str, start: usize, end: usize) -> TextRange {
    let range = |start: usize, end: usize| {
        TextRange::new(TextSize::from(start as u32), TextSize::from(end as u32))
    };
    let line_start = source[..start].rfind('\n').map_or(0, |index| index + 1);
    let line_end = source[end..]
        .find('\n')
        .map_or(source.len(), |index| end + index);
    let blank = |text: &str| {
        text.bytes()
            .all(|byte| matches!(byte, b' ' | b'\t' | b'\r'))
    };
    if !blank(&source[line_start..start]) || !blank(&source[end..line_end]) {
        return range(start, end);
    }
    range(line_start, (line_end + 1).min(source.len()))
}

/// Builds an inspection for a [`DeclaredAnalyzer`] in PHP with all standard
/// built-in fixes plus [`PhpEditFix`] and [`ClassConstantFix`].
pub fn php_analyzer_inspection<A: DeclaredAnalyzer + 'static>(analyzer: A) -> Arc<dyn Inspection> {
    new_php_inspection(A::definition(), vec![Arc::new(analyzer)])
}

/// Builds a PHP inspection from `definition` and `analyzers` with all standard
/// built-in fixes plus [`PhpEditFix`] and [`ClassConstantFix`].
pub fn new_php_inspection(
    definition: InspectionDefinition,
    analyzers: Vec<Arc<dyn ProblemAnalyzer>>,
) -> Arc<dyn Inspection> {
    Arc::new(BoundInspection {
        definition,
        analyzers,
        fixes: vec![Arc::new(PhpEditFix), Arc::new(ClassConstantFix)],
        bind: Some(Arc::new(|_, payload| suggestion_bound_fixes(payload))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use swlsp_ide::inspections::test_support::{check_only_fix, fix_context, quick_fix_with_id};
    use swlsp_language::LanguageId;
    use swlsp_lsp::{InspectionSpec, RuleSpec, TextDocument};
    use swlsp_parser_php::query as phpquery;
    use swlsp_parser_php::syntax::PHP_MEMBER_CALL;

    const RULE: RuleSpec = RuleSpec::warning("php.test.edit", "Apply the test rewrite.");

    struct TestPhpRewrite;

    impl ProblemAnalyzer for TestPhpRewrite {
        fn analyze(
            &self,
            _: &Context,
            document: &Arc<TextDocument>,
        ) -> Result<Vec<Problem>, BoxError> {
            let root = document.root().unwrap();
            let mut problems = Vec::new();
            for call in phpquery::nodes(&root, &[PHP_MEMBER_CALL]) {
                if phpquery::call_method_name(&call) == "oldMethod" {
                    let name = crate::diagnostics::call_target_name(&call).unwrap();
                    problems.push(
                        Problem::from_rule(&RULE, name.range_trimmed_trivia(), "Use newMethod()")
                            .with_element(call.clone())
                            .with_php_edit(
                                PhpEditPlan::new("Migrate to newMethod()")
                                    .replace_node(&name, PhpSnippet::raw("newMethod"))
                                    .append_argument(
                                        &call,
                                        PhpSnippet::class_const(
                                            "Shopware\\Core\\Checkout\\CheckoutPermissions",
                                            "SKIP_CART_PERSISTENCE",
                                        ),
                                    )
                                    .clean_imports(),
                            ),
                    );
                }
            }
            Ok(problems)
        }
    }

    impl DeclaredAnalyzer for TestPhpRewrite {
        const INSPECTION: InspectionSpec = InspectionSpec::new(
            "php.test.edit",
            "Test PHP edit.",
            "",
            &[LanguageId::Php],
            "test",
        );
        const RULES: &'static [RuleSpec] = &[RULE];
    }

    #[test]
    fn php_edit_fix_combines_edits_imports_and_return_type() {
        std::hint::black_box(swlsp_parser_php::parse as fn(&str) -> _);
        let inspection = php_analyzer_inspection(TestPhpRewrite);
        let before = "<?php\nnamespace App;\n\nclass Foo {\n    public function run($x): void {\n        $x->{|php.test.edit:oldMethod|}();\n    }\n}\n";
        let after = "<?php\nnamespace App;\n\nuse Shopware\\Core\\Checkout\\CheckoutPermissions;\n\nclass Foo {\n    public function run($x): void {\n        $x->newMethod(CheckoutPermissions::SKIP_CART_PERSISTENCE);\n    }\n}\n";
        let presentation = check_only_fix(inspection.as_ref(), "file:///Foo.php", before, after);
        assert_eq!(presentation.title, "Migrate to newMethod()");
        assert!(presentation.preferred);
    }

    #[test]
    fn php_edit_fix_type_expr_imports_union_and_nullable_types() {
        std::hint::black_box(swlsp_parser_php::parse as fn(&str) -> _);
        const TYPE_RULE: RuleSpec = RuleSpec::hint("php.test.type", "Add return type.");

        struct ReturnTypeAnalyzer;
        impl ProblemAnalyzer for ReturnTypeAnalyzer {
            fn analyze(
                &self,
                _: &Context,
                document: &Arc<TextDocument>,
            ) -> Result<Vec<Problem>, BoxError> {
                let root = document.root().unwrap();
                let method = phpquery::methods(&phpquery::classes(&root)[0])[0].clone();
                let name =
                    phpquery::direct_child(&method, swlsp_parser_php::syntax::PHP_NAME).unwrap();
                Ok(vec![
                    Problem::from_rule(&TYPE_RULE, name.range_trimmed_trivia(), "Add type")
                        .with_element(method.clone())
                        .with_php_edit(PhpEditPlan::new("Add return type").set_return_type(
                            &method,
                            PhpSnippet::type_expr("?\\Psr\\Log\\LoggerInterface"),
                        )),
                ])
            }
        }
        impl DeclaredAnalyzer for ReturnTypeAnalyzer {
            const INSPECTION: InspectionSpec = InspectionSpec::new(
                "php.test.type",
                "Test type edit.",
                "",
                &[LanguageId::Php],
                "test",
            );
            const RULES: &'static [RuleSpec] = &[TYPE_RULE];
        }

        let inspection = php_analyzer_inspection(ReturnTypeAnalyzer);
        let before = "<?php\nnamespace App;\n\nclass Foo {\n    public function {|php.test.type:logger|}() {}\n}\n";
        let after = "<?php\nnamespace App;\n\nuse Psr\\Log\\LoggerInterface;\n\nclass Foo {\n    public function logger(): ?LoggerInterface {}\n}\n";
        check_only_fix(inspection.as_ref(), "file:///Foo.php", before, after);
    }

    #[test]
    fn php_edit_fix_rejects_stale_expected_text() {
        std::hint::black_box(swlsp_parser_php::parse as fn(&str) -> _);
        let inspection = php_analyzer_inspection(TestPhpRewrite);
        let before = "<?php\nnamespace App;\nclass Foo { public function run($x) { $x->{|php.test.edit:oldMethod|}(); } }\n";
        let (doc, problems) = swlsp_ide::inspections::test_support::check_diagnostics(
            inspection.as_ref(),
            "file:///Foo.php",
            before,
        );
        let mut bad = problems[0].fixes[0].clone();
        bad.payload = Some(serde_json::json!({
            "title": "Bad",
            "ops": [{"op": "replaceRange", "start": 0, "end": 5, "expected": "nope", "snippet": {"text": "x"}}],
        }));
        let ctx = fix_context(&doc, &problems[0], &bad, None);
        let fix = quick_fix_with_id(inspection.as_ref(), PHP_EDIT_FIX_ID);
        let err = fix
            .as_rewrite()
            .unwrap()
            .build(&Context::background(), &ctx)
            .unwrap_err();
        assert!(swlsp_lsp::is_stale_error(err.as_ref()));
    }
}
