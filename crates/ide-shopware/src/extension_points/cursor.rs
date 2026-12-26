//! The route, service or class at the cursor.

use swlsp_language::LanguageId;
use swlsp_lsp::CodeActionRequest;
use swlsp_parser_php::query as phpquery;
use swlsp_parser_twig::query as twigquery;
use swlsp_php_semantic::SymbolKind;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use super::contract::vendor;
use super::lookup::Lookup;

/// What the cursor points at.
pub(crate) struct CursorTarget {
    /// A route name, a service ID, a class or `Class::method`.
    pub name: String,
    /// The class is declared right here, in the user's own code.
    pub own: bool,
}

pub(crate) fn cursor_target(lookup: &Lookup, request: &CodeActionRequest) -> Option<CursorTarget> {
    let (document, node) = (request.document.as_ref()?, request.node.as_ref()?);
    let name = match document.language? {
        LanguageId::Php => return php_target(lookup, request, node),
        LanguageId::Twig => {
            let routes = lookup.routes.as_ref()?;
            routes
                .twig_calls
                .is_route_name(&document.uri, node)
                .then(|| twigquery::literal_string_at(node))
                .flatten()
                .and_then(|literal| twigquery::string_value(&literal))?
        }
        LanguageId::Xml if swlsp_symfony::xml_service_is_service_reference(node) => {
            swlsp_symfony::xml_service_reference_name(node)?
        }
        LanguageId::Yaml if swlsp_symfony::is_yaml_argument_service_id(node) => {
            swlsp_symfony::yaml_service_reference_name(node)?
        }
        _ => return None,
    };
    (!name.is_empty()).then_some(CursorTarget { name, own: false })
}

fn php_target(
    lookup: &Lookup,
    request: &CodeActionRequest,
    node: &SyntaxNode,
) -> Option<CursorTarget> {
    let context = swlsp_lsp_phpanalysis::request_context(&lookup.php, &request.syntax)?;
    if swlsp_symfony::is_php_route_name_in_context(Some(&context), node) {
        let name = phpquery::string_value(node);
        return (!name.is_empty()).then_some(CursorTarget { name, own: false });
    }
    let offset = node.range_trimmed_trivia().start().into();
    let symbol = swlsp_php::symbol_at(&context.document, &context.snapshot, offset)?;
    let (class, method) = match symbol.kind {
        SymbolKind::Class | SymbolKind::Interface => (symbol, String::new()),
        SymbolKind::Method => (
            context.snapshot.symbol(&symbol.container)?,
            format!("::{}", symbol.name),
        ),
        _ => return None,
    };
    let declared_here = request
        .document
        .as_ref()
        .and_then(|document| swlsp_uriutil::path(&document.uri).ok())
        .is_some_and(|path| path == class.path.as_str());
    Some(CursorTarget {
        name: format!("{}{method}", class.fully_qualified),
        own: declared_here && is_own(&class.fully_qualified, &class.path),
    })
}

/// Whether a class belongs to the user: neither installed by Composer nor
/// part of Shopware.
pub(crate) fn is_own(class: &str, path: &str) -> bool {
    !path.is_empty()
        && !path.contains("://")
        && !path.replace('\\', "/").contains("/vendor/")
        && vendor(class) != "Shopware"
}
