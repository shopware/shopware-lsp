//! The PHP language domain: semantic features of plain PHP code,
//! independent of any framework.

mod class_move;
pub mod codeaction;
mod context;
mod diagnostics;
pub mod folding;
pub mod formatting;
pub mod inlay;
pub mod inspections;
mod phpunit;
mod psr4;
pub mod selection;
pub mod semantic;

use std::sync::Arc;

use swlsp_ide::{Domain, Registrar, Services};
use swlsp_ide_php_support::ServicesPhpExt as _;
use swlsp_language::LanguageId;
use swlsp_lsp::{Context, SyntaxContext};

pub use context::enrich_php_context;

pub const DOMAIN: Domain = Domain {
    id: "php",
    register,
};

fn register(server: &Registrar<'_>, s: &Services) {
    let php = s.php_index();
    server.context_enricher(
        LanguageId::Php,
        Arc::new(move |ctx: &Context, syntax: &SyntaxContext| {
            enrich_php_context(ctx, &php, syntax)
        }),
    );
    server.suppressions(LanguageId::Php, swlsp_lsp_phpanalysis::suppression_reader());

    server.inlay_hint(Arc::new(crate::inlay::PhpUnitProviderProvider::new(
        s.php(),
    )));
    diagnostics::register(server, s);

    // The formatter is offered in every presentation: an editor asks the
    // formatter its user chose.
    let formatter = Arc::new(crate::formatting::PhpProvider::new(
        swlsp_php_format::Options {
            declare_on_opening_tag: s.php_declare_on_opening_tag,
            line_width: s
                .php_line_width
                .map_or(swlsp_php_format::RECOMMENDED_LINE_WIDTH, |width| {
                    width as usize
                }),
        },
    ));
    server.formatting(formatter.clone());
    server.range_formatting(formatter);

    // A framework presentation shows the framework's features only: the
    // editor's own PHP support serves the language.
    if server.framework_presentation() {
        return;
    }
    let features = s.require::<swlsp_lsp_phpsemantic::Provider>();
    server.completion(features.clone());
    server.definition(features.clone());
    server.type_definition(Arc::new(swlsp_lsp_phpsemantic::TypeDefinition(
        features.clone(),
    )));
    server.declaration(Arc::new(swlsp_lsp_phpsemantic::Declaration(
        features.clone(),
    )));
    server.implementation(features.clone());
    server.type_hierarchy(features.clone());
    server.call_hierarchy(features.clone());
    server.references(features.clone());
    server.hover(features.clone());
    server.document_symbol(features.clone());
    server.document_highlight(features.clone());
    server.signature_help(features.clone());
    server.folding_range(Arc::new(crate::folding::PhpFoldingProvider::new()));
    server.selection_range(Arc::new(crate::selection::PhpSelectionRangeProvider::new()));
    server.semantic_tokens(Arc::new(crate::semantic::EmbeddedLanguageProvider::new(
        s.php(),
    )));
    if server.domain_enabled("php") {
        let tests = Arc::new(phpunit::PHPUnit::new(
            s.php_index(),
            server.server.downgrade(),
        ));
        server.code_lens(tests.clone());
        server.action(tests);
        server.file_rename(Arc::new(class_move::ClassMove(s.php_index())));
        server.semantic_tokens(Arc::new(semantic::PhpSymbolProvider(s.php())));
        server.inlay_hint(Arc::new(inlay::ArgumentHints {
            php: s.php_index(),
            server: server.server.downgrade(),
        }));
        server.action(Arc::new(codeaction::PhpImportsProvider::new(s.php())));
        server.action(Arc::new(codeaction::PhpExtractVariableProvider::new(
            s.php(),
        )));
        server.action(Arc::new(codeaction::PhpExtractMethodProvider::new(s.php())));
    }
}
