//! Standalone development logging in shipped extension scripts.
use crate::diagnostics::{DeclaredAnalyzer, ProblemAnalyzer};
use std::sync::Arc;
use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionSpec, Problem, RuleSpec, TextDocument};
use swlsp_parser_js::{query as js, syntax::*};
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

pub(crate) struct DebugOutput;
const RULE: RuleSpec = RuleSpec::hint(
    "shopware.javascript.debug_output",
    "Remove temporary console.log, console.debug or console.trace calls from shipped scripts or guard them for development.",
)
.exceptions("Checks standalone calls in extension Administration and Storefront sources. Conditional branches, test files and error logging are skipped.")
.opt_out("Suppress intentional console output.");

impl DeclaredAnalyzer for DebugOutput {
    const INSPECTION: InspectionSpec = InspectionSpec::new(
        "shopware.javascript.debug_output",
        "Unguarded console output in Administration and Storefront extension sources.",
        "shopware",
        &[LanguageId::JavaScript],
        "shopware-lsp",
    );
    const RULES: &'static [RuleSpec] = &[RULE];
}

fn extension_source(uri: &str) -> bool {
    ["administration", "storefront"].iter().any(|app| {
        let Some((prefix, file)) = uri.split_once(&format!("/Resources/app/{app}/src/")) else {
            return false;
        };
        !prefix
            .rsplit('/')
            .next()
            .is_some_and(|dir| dir.eq_ignore_ascii_case(app))
            && (file.ends_with(".js") || file.ends_with(".ts"))
            && !file
                .split('/')
                .any(|part| matches!(part, "test" | "tests" | "__tests__" | "spec"))
            && !file.contains(".spec.")
            && !file.contains(".test.")
    })
}

fn unguarded(call: &SyntaxNode) -> bool {
    // Restrict to a single expression statement. This also excludes
    // short-circuit logging and calls in a ternary or return expression.
    call.parent().is_some_and(|statement| {
        statement.kind() == JS_EXPRESSION_STATEMENT
            && statement.children().count() == 1
            && statement.range_trimmed_trivia().start() == call.range_trimmed_trivia().start()
    }) && !call.ancestors().any(|node| {
        node.kind() == JS_EXPRESSION_STATEMENT
            && node
                .child_token_of_kind(TK_KEYWORD)
                .is_some_and(|t| t.text() == "if")
    })
}

impl ProblemAnalyzer for DebugOutput {
    fn input_revision(&self, _: &TextDocument) -> Option<u64> {
        Some(0)
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
    ) -> Result<Vec<Problem>, BoxError> {
        if !document.source().contains("console") || !extension_source(&document.uri) {
            return Ok(Vec::new());
        }
        let Some(root) = document.root() else {
            return Ok(Vec::new());
        };
        let mut problems = Vec::new();
        for call in js::iter_calls(&root, &["console.log", "console.debug", "console.trace"]) {
            ctx.check()?;
            if unguarded(&call)
                && let Some(callee) = js::call_callee(&call)
            {
                problems.push(Problem::from_rule(
                    &RULE,
                    callee.range_trimmed_trivia(),
                    "Review this console output before shipping. Remove debugging calls or guard them for development",
                ));
            }
        }
        Ok(problems)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::test_support::check_problems;
    #[test]
    fn debug_logging_excludes_guards_and_tests() {
        for app in ["storefront", "administration"] {
            let uri = format!("file:///plugin/src/Resources/app/{app}/src/main.js");
            check_problems(
                &DebugOutput,
                &uri,
                r"
            {|shopware.javascript.debug_output:console.log|}(value);
            function f() { {|shopware.javascript.debug_output:console.debug|}(value); }
            if (dev) { console.log(value); }
            dev && console.trace(value);
            console.error(value);
            logger.log(value);
            ",
            );
            check_problems(
                &DebugOutput,
                &uri.replace("main.js", "main.test.ts"),
                "console.log(value);",
            );
        }
    }
}
