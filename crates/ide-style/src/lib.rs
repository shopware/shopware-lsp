//! The SCSS domain: style classes, variables, mixins and functions.

mod callables;
mod classes;
pub mod codeaction;
pub mod color;
pub mod completion;
pub mod definition;
pub mod diagnostics;
pub mod hover;
mod imports;
pub mod inspections;
mod modules;
pub mod refactor;
pub mod reference;
pub mod semantic;
pub mod signature;
mod theme_field;
mod variables;

use std::sync::Arc;

use swlsp_ide::{Domain, Registrar, Services};
use swlsp_language::LanguageId;
use swlsp_lsp::comment_suppression_reader;

pub const DOMAIN: Domain = Domain {
    id: "scss",
    register,
};

fn register(server: &Registrar<'_>, s: &Services) {
    server.suppressions(
        LanguageId::Scss,
        comment_suppression_reader(&[
            swlsp_parser_scss::syntax::TK_LINE_COMMENT,
            swlsp_parser_scss::syntax::TK_BLOCK_COMMENT,
        ]),
    );
    server.rule_help(
        "scss",
        &[
            swlsp_lsp::RuleHelp {
                code: "scss.variable.unknown",
                fix: "Define the variable, or correct its name to one the workspace or a Shopware \
                  theme provides. A variable of a theme field must be declared in the theme's \
                  theme.json; in a theme, a quick fix adds the field.",
                exceptions: "Module variables (math.$pi) and named arguments are not checked. A \
                         variable bound anywhere in the file (a parameter, a loop variable) \
                         counts as defined. Nothing is reported until indexing has finished.",
                opt_out: "",
                url: "",
            },
            swlsp_lsp::RuleHelp {
                code: "scss.variable.prefer-css-variable",
                fix: "Read the custom property: var(--name). The Administration emits one for \
                      every variable of its variables.scss, and it follows runtime changes \
                      such as themes. A quick fix replaces the variable.",
                exceptions: "Only a variable of the Administration's variables.scss standing on \
                             its own in a declaration value is reported, from Shopware 6.5 on. \
                             A variable that is computed with, interpolated, passed to a \
                             function or mixin, used in a query or bound in the file itself is \
                             left alone: Sass needs its value at build time.",
                opt_out: "",
                url: "",
            },
            swlsp_lsp::RuleHelp {
                code: "scss.mixin.missing-argument",
                fix: "Pass a value for each parameter the message names. In a mixin of your own \
                  you can give the parameter a default value instead.",
                exceptions: "An include that spreads a list or map (@include name($values...)) is \
                             not reported. Where several stylesheets define the mixin, one that \
                             accepts the include is enough. Administration and Storefront \
                             styles are kept apart.",
                opt_out: "",
                url: "",
            },
            swlsp_lsp::RuleHelp {
                code: "scss.mixin.invalid-argument",
                fix: "Remove the argument, or correct its name to a parameter of the mixin. The \
                  problem links to the mixin's definition.",
                exceptions: "A mixin that collects its remaining arguments ($args...) accepts \
                             any. Where several stylesheets define the mixin, one that accepts \
                             the include is enough.",
                opt_out: "",
                url: "",
            },
            swlsp_lsp::RuleHelp {
                code: "scss.mixin.unknown",
                fix: "Define the mixin, or correct its name to one the workspace, Shopware or \
                  Bootstrap provides.",
                exceptions: "Only Administration and Storefront styles are checked, and only when \
                             Shopware's own styles (in the Storefront, its copy of Bootstrap) \
                             are part of the workspace. An include from a module \
                             (theme.button) or in a file with @use ... as * is not reported. A \
                             mixin of a package in node_modules is not indexed: mark its \
                             include with a @noinspection comment.",
                opt_out: "",
                url: "",
            },
            swlsp_lsp::RuleHelp {
                code: "scss.function.missing-argument",
                fix: "Pass a value for each parameter the message names. In a function of your \
                  own you can give the parameter a default value instead.",
                exceptions: "A call that spreads a list or map (name($values...)) is not \
                             reported, nor is a function no indexed stylesheet defines: Sass \
                             writes such a call to the CSS. A function named like one of CSS or \
                             Sass (scale, color) is only checked in the file defining it. Where \
                             several stylesheets define the function, one that accepts the call \
                             is enough. Administration and Storefront styles are kept apart.",
                opt_out: "",
                url: "",
            },
            swlsp_lsp::RuleHelp {
                code: "scss.function.invalid-argument",
                fix: "Remove the argument, or correct its name to a parameter of the function. \
                  The problem links to the function's definition.",
                exceptions: "A function that collects its remaining arguments ($args...) accepts \
                             any. A function named like one of CSS or Sass (scale, color) is \
                             only checked in the file defining it. Where several stylesheets \
                             define the function, one that accepts the call is enough.",
                opt_out: "",
                url: "",
            },
            swlsp_lsp::RuleHelp {
                code: "scss.extend.missing",
                fix: "Correct the name, or declare the class or placeholder. Add !optional when \
                  it may be missing.",
                exceptions: "Only Administration and Storefront styles are checked, and only when \
                             Shopware's own styles (in the Storefront, its copy of Bootstrap) \
                             are part of the workspace. A class that an interpolated selector \
                             (.btn-#{$color}), Bootstrap's utilities or a mixin's & can produce \
                             counts as declared. Elements, pseudo-classes and interpolated \
                             names are not checked. Styles of a package in node_modules are not \
                             indexed: mark an @extend of their classes with a @noinspection \
                             comment.",
                opt_out: "",
                url: "",
            },
            swlsp_lsp::RuleHelp {
                code: "scss.import.missing",
                fix: "Correct the path, or create the stylesheet. The underscore of a partial \
                  and the .scss extension can be left out.",
                exceptions: "Only a path that must lead to a file of the project is reported: a \
                             relative one, or one whose first directory exists next to the \
                             stylesheet or below an alias (~scss, or a resolve entry in \
                             theme.json). A package that is not installed is not reported, nor \
                             is an @import that stays CSS (of a .css file or with a media \
                             query).",
                opt_out: "",
                url: "",
            },
            swlsp_lsp::RuleHelp {
                code: "scss.import.extension",
                fix: "Import the resource without .scss: @import \"~scss/variables\". A quick fix \
                  removes the extension.",
                exceptions: "Only @import of a path starting with ~scss in Administration files \
                         is checked.",
                opt_out: "",
                url: "",
            },
        ],
    );
    let styles = s.get::<swlsp_style::Index>();
    let supported_versions = s.value::<swlsp_shopware::SupportedVersions>().clone();
    server.inspection(inspections::new_scss_import(s.root.clone()));
    server.inspection(inspections::new_scss_css_variable(
        styles.clone(),
        supported_versions,
    ));
    server.inspection(inspections::new_scss_variable(
        styles.clone(),
        Some(s.symbols.clone()),
    ));
    server.inspection(inspections::new_scss_mixin(
        styles.clone(),
        Some(s.symbols.clone()),
    ));
    server.inspection(inspections::new_scss_function(
        styles.clone(),
        Some(s.symbols.clone()),
    ));
    server.inspection(inspections::new_scss_extend(
        styles.clone(),
        Some(s.symbols.clone()),
    ));
    if !server.domain_enabled("scss") {
        return;
    }
    server.completion(Arc::new(
        crate::completion::CallableCompletionProvider::new(styles.clone()),
    ));
    server.completion(Arc::new(crate::completion::ExtendCompletionProvider::new(
        styles.clone(),
    )));
    server.completion(Arc::new(crate::completion::ImportCompletionProvider::new(
        s.root.clone(),
    )));
    server.completion(Arc::new(
        crate::completion::VariableCompletionProvider::new(styles.clone()),
    ));
    server.definition(Arc::new(
        crate::definition::StyleClassDefinitionProvider::new(styles.clone()),
    ));
    server.definition(Arc::new(
        crate::definition::CallableDefinitionProvider::new(styles.clone()),
    ));
    server.definition(Arc::new(crate::definition::ImportDefinitionProvider::new(
        s.root.clone(),
    )));
    server.definition(Arc::new(
        crate::definition::VariableDefinitionProvider::new(styles.clone()),
    ));
    server.hover(Arc::new(crate::hover::CallableHoverProvider::new(
        s.root.clone(),
        styles.clone(),
    )));
    server.hover(Arc::new(crate::hover::VariableHoverProvider::new(
        s.root.clone(),
        styles.clone(),
    )));
    server.signature_help(Arc::new(crate::signature::CallableSignatureProvider::new(
        styles.clone(),
    )));
    server.references(Arc::new(
        crate::reference::StyleClassReferenceProvider::new(styles.clone()),
    ));
    server.references(Arc::new(crate::reference::CallableReferenceProvider::new(
        styles.clone(),
    )));
    server.references(Arc::new(crate::reference::VariableReferenceProvider::new(
        styles.clone(),
    )));
    server.semantic_tokens(Arc::new(crate::semantic::ScssSymbolProvider::new(
        s.root.clone(),
        styles.clone(),
    )));
    server.action(Arc::new(codeaction::ThemeFieldActionProvider::new(
        styles.clone(),
        Arc::new(server.server.downgrade()),
    )));
    server.rename(Arc::new(crate::refactor::ScssRenameProvider::new(
        s.root.clone(),
        styles.clone(),
        Some(server.server.downgrade()),
    )));
    if !server.framework_presentation() {
        server.document_color(Arc::new(crate::color::AdminScssColorProvider::new(styles)));
    }
}
